// SPDX-License-Identifier: MPL-2.0
mod motion;
mod package;
mod review_video;
use gpui::{App, Context, ObjectFit, RenderImage, Window, div, img, prelude::*, rgb};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(windows)]
mod hi_res {
    use std::sync::Arc;
    use std::time::Instant;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::{
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW, INFINITE,
        SetEvent, SetWaitableTimer, TIMER_ALL_ACCESS, WaitForMultipleObjects,
    };

    struct OwnedHandle(HANDLE);
    unsafe impl Send for OwnedHandle {}
    unsafe impl Sync for OwnedHandle {}

    impl OwnedHandle {
        fn raw(&self) -> HANDLE {
            self.0
        }
    }

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    pub(super) struct Interrupt {
        tx: async_channel::Sender<()>,
        event: Option<Arc<OwnedHandle>>,
    }

    impl Interrupt {
        pub(super) fn pair() -> (Self, CancelRx) {
            let (tx, rx) = async_channel::bounded::<()>(1);
            let event = unsafe { CreateEventW(None, true, false, None) }
                .ok()
                .map(|h| Arc::new(OwnedHandle(h)));
            let handle_for_rx = event.clone();
            (
                Self { tx, event },
                CancelRx {
                    rx,
                    event: handle_for_rx,
                },
            )
        }
        fn raw_ref(&self) -> Option<HANDLE> {
            self.event.as_ref().map(|e| e.raw())
        }
    }

    impl Drop for Interrupt {
        fn drop(&mut self) {
            let _ = self.tx.try_send(());
            if let Some(event) = self.raw_ref() {
                unsafe {
                    let _ = SetEvent(event);
                }
            }
        }
    }

    pub(super) struct CancelRx {
        rx: async_channel::Receiver<()>,
        event: Option<Arc<OwnedHandle>>,
    }

    pub(super) async fn sleep_or_cancel(
        deadline: Instant,
        cancel: CancelRx,
        executor: &gpui::BackgroundExecutor,
    ) {
        if let Some(event) = cancel.event.clone()
            && let Ok(timer) = unsafe {
                CreateWaitableTimerExW(
                    None,
                    None,
                    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    TIMER_ALL_ACCESS.0,
                )
            }
            .map(OwnedHandle)
        {
            let rx_fallback = cancel.rx;
            let fallback_deadline = deadline;
            // Recompute from the absolute deadline so executor scheduling
            // delay cannot stretch the frame period.
            let remaining = deadline.saturating_duration_since(Instant::now());
            let ok = if remaining.is_zero() {
                true
            } else {
                executor
                    .spawn(async move {
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            return true;
                        }
                        let due_100ns =
                            -((remaining.as_nanos() / 100).max(1).min(i64::MAX as u128) as i64);
                        let set = unsafe {
                            SetWaitableTimer(timer.raw(), &due_100ns, 0, None, None, false)
                        };
                        if set.is_err() {
                            return false;
                        }
                        unsafe {
                            let _ = WaitForMultipleObjects(
                                &[timer.raw(), event.raw()],
                                false,
                                INFINITE,
                            );
                        }
                        true
                    })
                    .await
            };
            if ok {
                return;
            }
            let remaining = fallback_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            let _ = futures::future::select(
                Box::pin(executor.timer(remaining)),
                Box::pin(rx_fallback.recv()),
            )
            .await;
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        let _ = futures::future::select(
            Box::pin(executor.timer(remaining)),
            Box::pin(cancel.rx.recv()),
        )
        .await;
    }
}

#[cfg(not(windows))]
mod hi_res {
    use std::time::Instant;

    pub(super) struct Interrupt(async_channel::Sender<()>);

    impl Interrupt {
        pub(super) fn pair() -> (Self, CancelRx) {
            let (tx, rx) = async_channel::bounded::<()>(1);
            (Self(tx), CancelRx(rx))
        }
    }

    impl Drop for Interrupt {
        fn drop(&mut self) {
            let _ = self.0.try_send(());
        }
    }

    pub(super) struct CancelRx(async_channel::Receiver<()>);

    pub(super) async fn sleep_or_cancel(
        deadline: Instant,
        cancel: CancelRx,
        executor: &gpui::BackgroundExecutor,
    ) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        let _ = futures::future::select(
            Box::pin(executor.timer(remaining)),
            Box::pin(cancel.0.recv()),
        )
        .await;
    }
}

struct Scene {
    id: &'static str,
    family: &'static str,
    name: &'static str,
    attribution: &'static str,
    poster: &'static [u8],
    motion: Option<&'static [u8]>,
    fps: u8,
    forward: bool,
}

#[derive(Clone, Copy)]
pub struct Landscape(&'static Scene);

impl PartialEq for Landscape {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}
impl Eq for Landscape {}

impl Landscape {
    pub const ALL: &'static [Self] = &include!(concat!(env!("OUT_DIR"), "/landscape_catalog.rs"));
    pub fn id(self) -> &'static str {
        self.0.id
    }
    pub fn name(self) -> &'static str {
        self.0.name
    }
    pub fn family(self) -> &'static str {
        self.0.family
    }
    pub fn attribution(self) -> &'static str {
        self.0.attribution
    }
    /// Short world source attribution string without shader/mod capture details.
    pub fn source_credit(self) -> &'static str {
        self.0
            .attribution
            .split(". Rendered in ")
            .next()
            .unwrap_or(self.0.attribution)
    }
    pub fn from_id(id: &str) -> Option<Self> {
        Self::lookup(Self::ALL, id)
    }
    pub fn shuffle(previous: Option<Self>, seed: u128) -> Self {
        Self::shuffle_in(Self::ALL, previous, seed)
    }
    fn shuffle_in(catalog: &[Self], previous: Option<Self>, seed: u128) -> Self {
        let mut choices: Vec<_> = catalog
            .iter()
            .copied()
            .filter(|view| previous.is_none_or(|old| old.family() != view.family()))
            .collect();
        if choices.is_empty() {
            choices.extend(
                catalog
                    .iter()
                    .copied()
                    .filter(|&view| Some(view) != previous),
            );
        }
        if choices.is_empty() {
            return catalog[0];
        }
        choices[(seed % choices.len() as u128) as usize]
    }
    fn lookup(catalog: &[Self], id: &str) -> Option<Self> {
        catalog.iter().copied().find(|view| view.id() == id)
    }
}

struct Frames<'a> {
    table: &'a [u8],
    images: &'a [u8],
    count: usize,
}
fn word(bytes: &[u8], offset: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?) as usize)
}
impl<'a> Frames<'a> {
    fn open(pack: &'a [u8]) -> Option<Self> {
        let count = word(pack, 0)?;
        if !(2..=1024).contains(&count) {
            return None;
        }
        let (header, images) = pack.split_at_checked((count + 2) * 4)?;
        let table = header.get(4..)?;
        if word(table, 0)? != 0 || word(table, count * 4)? != images.len() {
            return None;
        }
        Some(Self {
            table,
            images,
            count,
        })
    }
    fn at(&self, index: usize) -> Option<&'a [u8]> {
        if index >= self.count {
            return None;
        }
        let start = word(self.table, index * 4)?;
        let end = word(self.table, (index + 1) * 4)?;
        (start < end).then(|| self.images.get(start..end)).flatten()
    }
    fn index(&self, step: usize, forward: bool) -> usize {
        if forward {
            return step % self.count;
        }
        let cycle = (self.count - 1) * 2;
        let phase = step % cycle;
        phase.min(cycle - phase)
    }
}

fn decode(jpeg: &[u8]) -> Option<Arc<RenderImage>> {
    use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::BGRA);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    decoder.decode_headers().ok()?;
    if decoder.input_colorspace() == Some(ColorSpace::YCbCr) {
        let (width, height) = decoder.dimensions()?;
        let bytes = decoder.decode().ok()?;
        let image =
            image::RgbaImage::from_raw(width.try_into().ok()?, height.try_into().ok()?, bytes)?;
        return Some(Arc::new(RenderImage::new([image::Frame::new(image)])));
    }
    // Preserve the image crate's color handling for grayscale and CMYK posters.
    let mut rgba = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .ok()?
        .into_rgba8();
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(rgba)])))
}

/// Downsamples, applies multi-pass frosted Gaussian blur and saturation vibrance,
/// and pads a 1-texel clamped border so bilinear GPU upscaling has no transparent seams.
pub fn blur_backdrop(source: &RenderImage) -> Option<Arc<RenderImage>> {
    let size = source.size(0);
    let sw = u32::from(size.width) as usize;
    let sh = u32::from(size.height) as usize;
    let src = source.as_bytes(0)?;
    if sw == 0 || sh == 0 || src.len() < sw * sh * 4 {
        return None;
    }
    let bw = 120usize.min(sw);
    let bh = ((bw * sh) / sw).max(1);
    let n = bw * bh;
    let (mut b, mut g, mut r) = (vec![0i32; n], vec![0i32; n], vec![0i32; n]);
    for y in 0..bh {
        let sy0 = ((y * 4 + 1) * sh / (bh * 4)).min(sh - 1);
        let sy1 = ((y * 4 + 3) * sh / (bh * 4)).min(sh - 1);
        let (row0, row1) = (sy0 * sw, sy1 * sw);
        for x in 0..bw {
            let sx0 = ((x * 4 + 1) * sw / (bw * 4)).min(sw - 1);
            let sx1 = ((x * 4 + 3) * sw / (bw * 4)).min(sw - 1);
            let (mut sb, mut sg, mut sr) = (0i32, 0i32, 0i32);
            for p in [row0 + sx0, row0 + sx1, row1 + sx0, row1 + sx1] {
                let off = p * 4;
                sb += i32::from(src[off]);
                sg += i32::from(src[off + 1]);
                sr += i32::from(src[off + 2]);
            }
            let out = y * bw + x;
            b[out] = (sb + 2) >> 2;
            g[out] = (sg + 2) >> 2;
            r[out] = (sr + 2) >> 2;
        }
    }
    let (mut tmp_b, mut tmp_g, mut tmp_r) = (vec![0i32; n], vec![0i32; n], vec![0i32; n]);
    for _ in 0..2 {
        box_blur_h(&b, &mut tmp_b, bw, bh, 3);
        box_blur_h(&g, &mut tmp_g, bw, bh, 3);
        box_blur_h(&r, &mut tmp_r, bw, bh, 3);
        box_blur_v(&tmp_b, &mut b, bw, bh, 3);
        box_blur_v(&tmp_g, &mut g, bw, bh, 3);
        box_blur_v(&tmp_r, &mut r, bw, bh, 3);
    }
    let (pw, ph) = (bw + 2, bh + 2);
    let mut out = vec![255u8; pw * ph * 4];
    for y in 0..bh {
        for x in 0..bw {
            let i = y * bw + x;
            let (cb, cg, cr) = (b[i], g[i], r[i]);
            let luma = (218 * cr + 732 * cg + 74 * cb + 512) >> 10;
            let dst = ((y + 1) * pw + (x + 1)) * 4;
            out[dst] = (luma + (((cb - luma) * 145 + 50) / 100)).clamp(0, 255) as u8;
            out[dst + 1] = (luma + (((cg - luma) * 145 + 50) / 100)).clamp(0, 255) as u8;
            out[dst + 2] = (luma + (((cr - luma) * 145 + 50) / 100)).clamp(0, 255) as u8;
        }
    }
    let stride = pw * 4;
    for y in 1..=bh {
        let row = y * stride;
        out.copy_within(row + 4..row + 8, row);
        let last = row + bw * 4;
        out.copy_within(last..last + 4, last + 4);
    }
    out.copy_within(stride..stride * 2, 0);
    out.copy_within(bh * stride..(bh + 1) * stride, (bh + 1) * stride);
    let img = image::RgbaImage::from_raw(pw as u32, ph as u32, out)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(img)])))
}

fn box_blur_h(src: &[i32], dst: &mut [i32], w: usize, h: usize, radius: usize) {
    let div = (radius * 2 + 1) as i32;
    let half = div / 2;
    for y in 0..h {
        let row = y * w;
        let mut sum = src[row] * (radius as i32 + 1);
        for dx in 1..=radius {
            sum += src[row + dx.min(w - 1)];
        }
        for x in 0..w {
            dst[row + x] = (sum + half) / div;
            let left = src[row + x.saturating_sub(radius)];
            let right = src[row + (x + radius + 1).min(w - 1)];
            sum += right - left;
        }
    }
}

fn box_blur_v(src: &[i32], dst: &mut [i32], w: usize, h: usize, radius: usize) {
    let div = (radius * 2 + 1) as i32;
    let half = div / 2;
    for x in 0..w {
        let mut sum = src[x] * (radius as i32 + 1);
        for dy in 1..=radius {
            sum += src[dy.min(h - 1) * w + x];
        }
        for y in 0..h {
            dst[y * w + x] = (sum + half) / div;
            let top = src[y.saturating_sub(radius) * w + x];
            let bottom = src[(y + radius + 1).min(h - 1) * w + x];
            sum += bottom - top;
        }
    }
}

// GPUI omits a window from App::windows during input callbacks. Retire its atlas
// allocation after the callback, when the window is back in the app.
fn retire(image: Option<Arc<RenderImage>>, cx: &mut App) {
    if let Some(image) = image {
        cx.defer(move |app| app.drop_image(image, None));
    }
}

// Keep presentation anchored to the original cadence and skip elapsed slots
// after a stall. Decode at most one successor, regardless of the delay.
fn frame_deadline(due: Instant, now: Instant, period: Duration) -> (Instant, usize) {
    let late = now.saturating_duration_since(due);
    let skipped = late.as_nanos() / period.as_nanos();
    let aligned = if skipped == 0 {
        due
    } else {
        now - Duration::from_nanos((late.as_nanos() % period.as_nanos()) as u64)
    };
    (aligned, (skipped as usize).wrapping_add(1))
}

fn after_present(step: usize, due: Instant, now: Instant, period: Duration) -> (usize, Instant) {
    // Give each visible image at least half a period after a late decode.
    let (aligned, advance) = frame_deadline(due, now, period);
    (
        step.wrapping_add(advance - 1),
        (aligned + period).max(now + period / 2),
    )
}

/// Why Home scenery is not decoding. Keeping the reason named makes every
/// suspension explicit at the view boundary instead of collapsing it into one
/// boolean that cannot distinguish a pause from a hidden window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SuspendReason {
    Hidden,
    Minimized,
    Popup,
    ReducedMotion,
    Paused,
    PersonalWorld,
}

impl SuspendReason {
    pub const ALL: [Self; 6] = [
        Self::Hidden,
        Self::Minimized,
        Self::Popup,
        Self::ReducedMotion,
        Self::Paused,
        Self::PersonalWorld,
    ];
}

/// The single playback state applied to a `SceneView`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlaybackState {
    Playing,
    Suspended(SuspendReason),
}

impl PlaybackState {
    pub fn is_playing(self) -> bool {
        matches!(self, Self::Playing)
    }

    /// A suspended view must not retain a packaged movie reader or its queued
    /// frames. A retained reader is only valid while visible playback continues.
    fn releases_reader(self) -> bool {
        !self.is_playing()
    }

    /// Still posters may load while Home is visible but not animating. Hidden
    /// and minimized windows do not start new image work.
    fn decodes_poster(self) -> bool {
        !matches!(
            self,
            Self::Suspended(SuspendReason::Hidden | SuspendReason::Minimized)
        )
    }
}

/// Which parts of a `SceneView` transition changed. Combining both lets a
/// rotation that lands on a suspension schedule one decode for the final state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SceneTransition {
    landscape: bool,
    playback: bool,
}

impl SceneTransition {
    fn between(
        current: (Landscape, PlaybackState),
        next: (Landscape, PlaybackState),
    ) -> Option<Self> {
        let landscape = current.0 != next.0;
        let playback = current.1 != next.1;
        (landscape || playback).then_some(Self {
            landscape,
            playback,
        })
    }
}

/// How much of the one allowed packaged-decode retry remains. A timeout shows
/// the poster and retries once; a second timeout keeps bundled playback until a
/// deliberate visibility or scene transition starts a fresh budget. This
/// prevents a pathological frame from re-decoding forever while still treating
/// a single blocked decode as transient. Capacity and spawn failures do not
/// consume this budget: they keep bundled playback for the scene until an
/// explicit scene change.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum TimeoutRetry {
    #[default]
    Ready,
    Retried,
    Exhausted,
}

impl TimeoutRetry {
    /// Consumes a retry. Returns `false` once the bound is reached, including
    /// on every later call, so a fallback state cannot oscillate.
    fn retry(&mut self) -> bool {
        match self {
            Self::Ready => {
                *self = Self::Retried;
                true
            }
            Self::Retried | Self::Exhausted => {
                *self = Self::Exhausted;
                false
            }
        }
    }

    fn reset(&mut self) {
        *self = Self::Ready;
    }

    fn exhausted(self) -> bool {
        matches!(self, Self::Exhausted)
    }
}

#[derive(Default)]
struct Decoded {
    image: Option<Arc<RenderImage>>,
    blurred: Option<Arc<RenderImage>>,
    video: Option<review_video::Reader>,
    video_failed: bool,
    movie: Option<motion::Reader>,
    movie_failed: bool,
    cancelled: bool,
    timed_out: bool,
}

impl Decoded {
    /// The rate for the interval after the frame just decoded. A packaged or
    /// review failure presents bundled art, so even its first interval must use
    /// the bundled rate rather than the rate selected before the decode.
    fn pacing_fps(&self, selected: u8, bundled: u8) -> u8 {
        if self.movie_failed || self.video_failed {
            bundled
        } else {
            selected
        }
    }
}

pub struct SceneView {
    landscape: Landscape,
    video: Option<review_video::Reader>,
    decoder_cancel: review_video::Cancellation,
    video_failed: bool,
    movie: Option<motion::Reader>,
    movie_cancel: motion::Cancellation,
    /// Permanent packaged failure for this scene: corrupt media, exhausted
    /// native-worker capacity, or a worker that could not start. Only an
    /// explicit scene change clears it; pause and resume must not reopen a
    /// blocked decoder.
    movie_failed: bool,
    image: Option<Arc<RenderImage>>,
    blurred: Option<Arc<RenderImage>>,
    /// Landscape whose image is actually painted, which can lag a new selection
    /// until its poster decodes.
    shown: Option<Landscape>,
    viewport_px: (u32, u32),
    step: usize,
    poster_pending: bool,
    interrupt: Option<hi_res::Interrupt>,
    next_due: Option<Instant>,
    state: PlaybackState,
    timeout_retry: TimeoutRetry,
    busy: bool,
    motion_failed: bool,
    poster_failed: bool,
    generation: u64,
}

impl SceneView {
    pub fn new(
        landscape: Landscape,
        initial_viewport: (u32, u32),
        state: PlaybackState,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|view, app| {
            view.decoder_cancel.cancel();
            view.movie_cancel.cancel();
            view.movie.take();
            retire(view.image.take(), app);
            retire(view.blurred.take(), app);
        })
        .detach();
        let mut view = Self {
            landscape,
            video: None,
            decoder_cancel: Default::default(),
            video_failed: false,
            movie: None,
            movie_cancel: Default::default(),
            movie_failed: false,
            image: None,
            blurred: None,
            shown: None,
            viewport_px: initial_viewport,
            step: 0,
            poster_pending: true,
            interrupt: None,
            next_due: None,
            state,
            timeout_retry: TimeoutRetry::Ready,
            busy: false,
            motion_failed: false,
            poster_failed: false,
            generation: 0,
        };
        view.schedule(cx);
        view
    }

    pub fn set_viewport(&mut self, viewport: (u32, u32)) {
        if viewport.0 > 0 && viewport.1 > 0 {
            self.viewport_px = viewport;
        }
    }

    pub fn blurred_image(&self) -> Option<Arc<RenderImage>> {
        self.blurred.clone()
    }

    /// Landscape the view is currently painting, if its image has arrived.
    pub fn shown_landscape(&self) -> Option<Landscape> {
        self.shown
    }
    pub fn set_landscape(&mut self, landscape: Landscape, cx: &mut Context<Self>) {
        self.set_landscape_and_playback(landscape, self.state, cx);
    }
    /// Apply a named lifecycle state. Every transition retires the previous
    /// generation immediately; a decode that was already in flight then drops
    /// its reader, image and queue instead of publishing them into the view.
    pub fn set_playback(&mut self, state: PlaybackState, cx: &mut Context<Self>) {
        self.set_landscape_and_playback(self.landscape, state, cx);
    }
    /// Apply a landscape and playback state as one transition. A rotation that
    /// coincides with a suspension schedules the new poster under the final
    /// state instead of starting a decode that the suspension immediately
    /// cancels.
    pub fn set_landscape_and_playback(
        &mut self,
        landscape: Landscape,
        state: PlaybackState,
        cx: &mut Context<Self>,
    ) {
        let Some(change) =
            SceneTransition::between((self.landscape, self.state), (landscape, state))
        else {
            return;
        };
        self.interrupt.take();
        self.generation = self.generation.wrapping_add(1);
        std::mem::take(&mut self.decoder_cancel).cancel();
        std::mem::take(&mut self.movie_cancel).cancel();
        self.video.take();
        if change.landscape {
            self.video_failed = false;
            self.movie.take();
            self.movie_failed = false;
            self.landscape = landscape;
            self.motion_failed = false;
            self.poster_failed = false;
            self.step = 0;
            self.poster_pending = true;
        }
        if change.playback {
            self.state = state;
        }
        // Any deliberate visibility or scene change starts a fresh bounded
        // retry budget, even when the previous generation had fallen back.
        self.timeout_retry.reset();
        if state.releases_reader() {
            self.movie.take();
        }
        self.next_due = None;
        self.schedule(cx);
        if change.landscape {
            cx.notify();
        }
    }
    fn schedule(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.poster_failed {
            return;
        }
        let scene = self.landscape.0;
        let poster = self.poster_pending;
        let now = Instant::now();
        // A view that has a packaged movie never falls through to the local
        // FFmpeg experiment, even after a packaged decode failure.
        let packaged = package::discover().and_then(|package| package.view(scene.id));
        let movie = packaged.filter(|_| !self.movie_failed && !self.timeout_retry.exhausted());
        let video_source = if packaged.is_some() {
            None
        } else {
            review_video::Source::configured().filter(|_| !self.video_failed)
        };
        let fps = match movie {
            Some(movie) => movie.fps,
            None if video_source.is_some() => 30,
            None => scene.fps,
        };
        let (bytes, due, step) = if poster {
            if !self.state.decodes_poster() {
                return;
            }
            (scene.poster, now, 0)
        } else {
            if !self.state.is_playing() || self.motion_failed {
                return;
            }
            let Some(pack) = scene.motion else { return };
            let period = Duration::from_secs_f64(1. / f64::from(fps));
            let (due, advance) = frame_deadline(self.next_due.unwrap_or(now + period), now, period);
            let step = self.step.wrapping_add(advance);
            let Some(bytes) = Frames::open(pack).and_then(|f| f.at(f.index(step, scene.forward)))
            else {
                self.fallback(cx);
                return;
            };
            (bytes, due, step)
        };
        let previous_reader = self.video.take();
        let previous_movie = self.movie.take();
        let packaged = movie.is_some();
        let streamed = video_source.is_some();
        let target_size =
            (self.viewport_px.0 > 0 && self.viewport_px.1 > 0).then_some(self.viewport_px);
        let refresh_blur = poster || step.is_multiple_of(3);
        let decoder_cancel = self.decoder_cancel.clone();
        let movie_cancel = self.movie_cancel.clone();
        let generation = self.generation;
        let (interrupt, interrupted) = hi_res::Interrupt::pair();
        self.interrupt = Some(interrupt);
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let timeout_cancel = decoder_cancel.clone();
            let timeout_movie_cancel = movie_cancel.clone();
            let decode_job = cx.background_executor().spawn(async move {
                let mut decoded = Decoded::default();
                if let Some(movie) = movie {
                    if poster {
                        decoded.image = movie.poster().or_else(|| decode(bytes));
                        decoded.blurred = decoded.image.as_deref().and_then(blur_backdrop);
                        return decoded;
                    }
                    match motion::frame(previous_movie, movie, step, target_size, &movie_cancel) {
                        Ok((reader, image)) => {
                            if refresh_blur {
                                decoded.blurred = blur_backdrop(&image);
                            }
                            decoded.image = Some(image);
                            decoded.movie = Some(reader);
                        }
                        Err(motion::FrameError::Cancelled) => {
                            // The view transition already retired this decode.
                            // Publish nothing so the stale generation drops it
                            // without logging a failure or showing a fallback.
                            decoded.cancelled = true;
                        }
                        Err(motion::FrameError::TimedOut) => {
                            // A blocked or budget-exceeded decode is transient
                            // on its first occurrence; the view retries once
                            // before falling back to bundled playback.
                            decoded.timed_out = true;
                        }
                        Err(motion::FrameError::Unavailable(error)) => {
                            // No native slot is available, or the worker could
                            // not start. Retrying would churn on a blocked
                            // Media Foundation read, so this view keeps bundled
                            // playback until an explicit scene change.
                            eprintln!(
                                "Packaged scenery {}: {error}; keeping bundled playback until the scene changes",
                                scene.id
                            );
                            decoded.image = decode(bytes);
                            if refresh_blur {
                                decoded.blurred = decoded.image.as_deref().and_then(blur_backdrop);
                            }
                            decoded.movie_failed = true;
                        }
                        Err(motion::FrameError::Failed(error)) => {
                            eprintln!(
                                "Packaged scenery {}: {}; using bundled playback",
                                scene.id, error
                            );
                            decoded.image = decode(bytes);
                            if refresh_blur {
                                decoded.blurred = decoded.image.as_deref().and_then(blur_backdrop);
                            }
                            decoded.movie_failed = true;
                        }
                    }
                    return decoded;
                }
                if let Some(source) = video_source {
                    if poster {
                        decoded.image = source.poster(scene.id).or_else(|| decode(bytes));
                        decoded.blurred = decoded.image.as_deref().and_then(blur_backdrop);
                        return decoded;
                    }
                    match review_video::Reader::frame(
                        previous_reader,
                        decoder_cancel,
                        source,
                        scene.id,
                        step,
                    ) {
                        Ok((reader, image)) => {
                            if refresh_blur {
                                decoded.blurred = blur_backdrop(&image);
                            }
                            decoded.image = Some(image);
                            decoded.video = Some(reader);
                        }
                        Err(err) => {
                            eprintln!(
                                "H.264 scenery {}: {}; using bundled playback",
                                scene.id, err
                            );
                            decoded.image = decode(bytes);
                            if refresh_blur {
                                decoded.blurred = decoded.image.as_deref().and_then(blur_backdrop);
                            }
                            decoded.video_failed = true;
                        }
                    }
                    return decoded;
                }
                decoded.image = decode(bytes);
                if refresh_blur {
                    decoded.blurred = decoded.image.as_deref().and_then(blur_backdrop);
                }
                decoded
            });
            let decoded = if (packaged || streamed) && !poster {
                let timeout = cx.background_executor().timer(Duration::from_secs(3));
                match futures::future::select(decode_job, Box::pin(timeout)).await {
                    futures::future::Either::Left((result, _)) => result,
                    futures::future::Either::Right((_, pending)) => {
                        if packaged {
                            // A blocking Media Foundation read cannot be
                            // interrupted. Cancel the token first so the worker
                            // stops before opening or reading another frame,
                            // then abandon the job and show the poster. The view
                            // retries once before keeping bundled playback.
                            timeout_movie_cancel.cancel();
                            drop(pending);
                            Decoded {
                                timed_out: true,
                                ..Decoded::default()
                            }
                        } else {
                            timeout_cancel.cancel();
                            pending.await
                        }
                    }
                }
            } else {
                decode_job.await
            };
            let interval_fps = decoded.pacing_fps(fps, scene.fps);
            let Decoded {
                image: decoded,
                blurred,
                video: reader,
                video_failed,
                movie: movie_reader,
                movie_failed,
                cancelled,
                timed_out,
            } = decoded;
            hi_res::sleep_or_cancel(due, interrupted, cx.background_executor()).await;
            let _ = this.update(cx, |view, cx| {
                view.busy = false;
                view.interrupt.take();
                if view.generation != generation {
                    // A superseded decode may finish after a pause, hide,
                    // minimize or scene change. Retire its image, reader and
                    // queued frames instead of storing them for a later resume.
                    drop(movie_reader);
                    drop(reader);
                    drop(decoded);
                    drop(blurred);
                    view.schedule(cx);
                    return;
                }
                if cancelled || timed_out {
                    // Retire the token that the abandoned decode held. A
                    // cancellation normally matches a generation change above
                    // and also lands here when a future caller cancels without
                    // changing scenes. A timeout retries once, then leaves
                    // packaged playback off until a deliberate transition.
                    std::mem::take(&mut view.movie_cancel);
                    view.movie.take();
                    if timed_out {
                        let retrying = view.timeout_retry.retry();
                        view.next_due = None;
                        // Keep the frame already painted for this landscape;
                        // only request a poster when the scene has none yet.
                        view.poster_pending = view.shown != Some(view.landscape);
                        if retrying {
                            eprintln!(
                                "Packaged scenery {}: timed out; retrying once",
                                view.landscape.id()
                            );
                        } else {
                            eprintln!(
                                "Packaged scenery {}: timed out again; using bundled playback",
                                view.landscape.id()
                            );
                        }
                        cx.notify();
                    }
                    view.schedule(cx);
                    return;
                }
                view.movie = movie_reader;
                view.video = reader;
                view.video_failed |= video_failed;
                view.movie_failed |= movie_failed;
                if let Some(image) = decoded {
                    retire(view.image.replace(image), cx);
                    if let Some(blur) = blurred {
                        retire(view.blurred.replace(blur), cx);
                    }
                    view.shown = Some(view.landscape);
                    view.poster_pending = false;
                    if !poster {
                        let period = Duration::from_secs_f64(1. / f64::from(interval_fps));
                        let (phase, next) = after_present(step, due, Instant::now(), period);
                        view.step = phase;
                        view.next_due = Some(next);
                    }
                    cx.notify();
                } else if poster {
                    view.poster_failed = true;
                    retire(view.image.take(), cx);
                    retire(view.blurred.take(), cx);
                    view.shown = None;
                    cx.notify();
                } else {
                    view.fallback(cx);
                }
                view.schedule(cx);
            });
        })
        .detach();
    }
    fn fallback(&mut self, cx: &mut Context<Self>) {
        self.motion_failed = true;
        self.poster_pending = true;
        self.schedule(cx);
        cx.notify();
    }
}

impl Render for SceneView {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let scale = window.scale_factor();
        let viewport = window.viewport_size();
        self.viewport_px = (
            (f32::from(viewport.width) * scale).round().max(0.) as u32,
            (f32::from(viewport.height) * scale).round().max(0.) as u32,
        );
        div()
            .size_full()
            .overflow_hidden()
            .bg(rgb(0x252525))
            .when_some(self.image.clone(), |view, image| {
                view.child(img(image).size_full().object_fit(ObjectFit::Cover))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn solid(width: u32, height: u32, color: [u8; 4]) -> RenderImage {
        let mut raw = Vec::with_capacity((width as usize * height as usize) * 4);
        for _ in 0..width * height {
            raw.extend_from_slice(&color);
        }
        let image = image::RgbaImage::from_raw(width, height, raw).unwrap();
        RenderImage::new([image::Frame::new(image)])
    }

    fn frame_pack(frames: &[&[u8]]) -> Vec<u8> {
        let mut pack = Vec::new();
        pack.extend_from_slice(&(frames.len() as u32).to_le_bytes());
        let mut offset = 0u32;
        for frame in frames {
            pack.extend_from_slice(&offset.to_le_bytes());
            offset += frame.len() as u32;
        }
        pack.extend_from_slice(&offset.to_le_bytes());
        for frame in frames {
            pack.extend_from_slice(frame);
        }
        pack
    }

    fn table_word(pack: &mut [u8], index: usize, value: u32) {
        let offset = 4 + index * 4;
        pack[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn late_decode_skips_stale_frames_and_spaces_the_next_presentation() {
        let due = Instant::now();
        let period = Duration::from_millis(40);
        let late = due + Duration::from_millis(115);
        let (step, next) = after_present(1, due, late, period);
        assert_eq!(step, 3);
        assert_eq!(next, late + period / 2);
        assert_eq!(after_present(1, due, due, period), (1, due + period));
    }

    #[test]
    fn every_named_suspension_releases_the_retained_movie_reader() {
        for reason in SuspendReason::ALL {
            let state = PlaybackState::Suspended(reason);
            assert!(!state.is_playing(), "{reason:?}");
            assert!(state.releases_reader(), "{reason:?}");
        }
        assert!(!PlaybackState::Playing.releases_reader());
    }

    #[test]
    fn only_visible_non_animating_states_load_a_still_poster() {
        for reason in [
            SuspendReason::Paused,
            SuspendReason::Popup,
            SuspendReason::ReducedMotion,
            SuspendReason::PersonalWorld,
        ] {
            assert!(
                PlaybackState::Suspended(reason).decodes_poster(),
                "{reason:?}"
            );
        }
        for reason in [SuspendReason::Hidden, SuspendReason::Minimized] {
            assert!(
                !PlaybackState::Suspended(reason).decodes_poster(),
                "{reason:?}"
            );
        }
        assert!(PlaybackState::Playing.decodes_poster());
    }

    #[test]
    fn a_rotation_and_suspension_form_one_scene_transition() {
        let first = Landscape::ALL[0];
        let second = Landscape::ALL
            .iter()
            .copied()
            .find(|scene| *scene != first)
            .expect("catalog has at least two landscapes");
        let playing = PlaybackState::Playing;
        let world = PlaybackState::Suspended(SuspendReason::PersonalWorld);

        assert_eq!(
            SceneTransition::between((first, playing), (first, playing)),
            None
        );
        assert_eq!(
            SceneTransition::between((first, playing), (second, world)),
            Some(SceneTransition {
                landscape: true,
                playback: true,
            }),
            "the final suspension must not start a decode under the old state"
        );
    }

    #[test]
    fn a_fallback_decode_paces_the_first_bundled_interval_at_the_bundled_rate() {
        let selected = 60;
        let bundled = 10;
        assert_eq!(
            Decoded::default().pacing_fps(selected, bundled),
            selected,
            "a packaged frame keeps its manifest rate"
        );
        assert_eq!(
            Decoded {
                movie_failed: true,
                ..Decoded::default()
            }
            .pacing_fps(selected, bundled),
            bundled,
            "the first bundled frame must not inherit the failed packaged rate"
        );
        assert_eq!(
            Decoded {
                video_failed: true,
                ..Decoded::default()
            }
            .pacing_fps(30, bundled),
            bundled
        );
    }

    #[test]
    fn a_packaged_timeout_gets_one_retry_then_falls_back_for_good() {
        let mut retry = TimeoutRetry::Ready;
        assert!(!retry.exhausted());
        assert!(retry.retry(), "the first timeout may retry once");
        assert_eq!(retry, TimeoutRetry::Retried);
        assert!(!retry.retry(), "the second timeout must fall back");
        assert_eq!(retry, TimeoutRetry::Exhausted);
        assert!(!retry.retry(), "fallback must not oscillate");
        assert!(retry.exhausted());
    }

    #[test]
    fn a_deliberate_transition_refreshes_the_retry_budget() {
        let mut retry = TimeoutRetry::Ready;
        assert!(retry.retry());
        assert!(!retry.retry());
        assert!(retry.exhausted());

        retry.reset();
        assert_eq!(retry, TimeoutRetry::Ready);
        assert!(retry.retry(), "a fresh transition may retry again");
    }

    #[test]
    #[ignore = "timing report for the native CI matrix; run with --ignored --nocapture"]
    fn report_bundled_decode_timing() {
        let mut samples = Vec::new();
        for view in Landscape::ALL {
            let Some(pack) = view.0.motion.and_then(Frames::open) else {
                continue;
            };
            for i in (0..pack.count).step_by((pack.count / 8).max(1)) {
                let bytes = pack.at(i).unwrap();
                let start = Instant::now();
                let image = decode(bytes).unwrap();
                samples.push(start.elapsed().as_micros());
                std::hint::black_box(image);
            }
        }
        assert!(!samples.is_empty());
        samples.sort_unstable();
        println!(
            "Native JPEG decode, {} {}: {} samples, p50 {} us, p95 {} us",
            std::env::consts::OS,
            std::env::consts::ARCH,
            samples.len(),
            samples[samples.len() / 2],
            samples[95 * samples.len() / 100]
        );
    }
    #[test]
    #[ignore = "release benchmark comparing three JPEG color conversion paths"]
    fn compare_bundled_decode_paths() {
        use std::hint::black_box;
        use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

        let mut scenes = Landscape::ALL.to_vec();
        scenes.sort_by_key(|scene| scene.id());
        let mut frames = Vec::new();
        for scene in scenes {
            if let Some(bytes) = scene.0.motion {
                let pack = Frames::open(bytes).unwrap();
                frames.extend([pack.at(0).unwrap(), pack.at(pack.count / 2).unwrap()]);
            }
        }
        assert!(!frames.is_empty());

        let decode_path = |jpeg: &[u8], mode: Option<ColorSpace>| {
            let mut pixels = match mode {
                None => image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
                    .unwrap()
                    .into_rgba8()
                    .into_raw(),
                Some(color) => zune_jpeg::JpegDecoder::new_with_options(
                    ZCursor::new(jpeg),
                    DecoderOptions::default().jpeg_set_out_colorspace(color),
                )
                .decode()
                .unwrap(),
            };
            if mode != Some(ColorSpace::BGRA) {
                for pixel in pixels.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
            }
            pixels
        };
        let paths = [None, Some(ColorSpace::RGBA), Some(ColorSpace::BGRA)];
        let mut samples = [Vec::new(), Vec::new(), Vec::new()];
        for repetition in 0..=15 {
            for (index, jpeg) in frames.iter().enumerate() {
                for offset in 0..paths.len() {
                    let path = (offset + repetition + index) % paths.len();
                    let start = Instant::now();
                    let pixels = decode_path(black_box(jpeg), paths[path]);
                    let elapsed = start.elapsed().as_micros();
                    if repetition == 0 {
                        assert_eq!(pixels, decode_path(jpeg, None));
                        assert!(
                            pixels
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .all(|pixel| pixel[3] == 255)
                        );
                    } else {
                        samples[path].push(elapsed);
                    }
                    black_box(pixels);
                }
            }
        }
        for (label, mut times) in ["image RGBA + swap", "Zune RGBA + swap", "Zune BGRA"]
            .into_iter()
            .zip(samples)
        {
            times.sort_unstable();
            println!(
                "{label}: {} samples, median {} us, p95 {} us",
                times.len(),
                times[times.len() / 2],
                times[(times.len() * 95).div_ceil(100) - 1]
            );
        }
    }

    #[test]
    fn optimized_decode_preserves_poster_colors_and_alpha() {
        for scene in Landscape::ALL {
            let mut reference =
                image::load_from_memory_with_format(scene.0.poster, image::ImageFormat::Jpeg)
                    .unwrap()
                    .into_rgba8();
            for pixel in reference.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            assert_eq!(
                decode(scene.0.poster).unwrap().as_bytes(0),
                Some(reference.as_raw().as_slice()),
                "{}",
                scene.id()
            );
        }
    }
    #[test]
    fn prefetch_preserves_the_due_time_and_skips_missed_slots() {
        let due = Instant::now() + Duration::from_secs(1);
        let period = Duration::from_millis(40);
        assert_eq!(frame_deadline(due, due - period, period), (due, 1));
        assert_eq!(
            frame_deadline(due, due + Duration::from_millis(95), period),
            (due + 2 * period, 3)
        );
    }
    #[test]
    fn wind_advances_at_camera_turns_and_at_the_loop_seam() {
        let f = Frames {
            table: &[],
            images: &[],
            count: 4,
        };
        assert_eq!(
            (0..7).map(|i| f.index(i, true)).collect::<Vec<_>>(),
            [0, 1, 2, 3, 0, 1, 2]
        );
        assert_eq!(
            (0..7).map(|i| f.index(i, false)).collect::<Vec<_>>(),
            [0, 1, 2, 3, 2, 1, 0]
        );
    }
    #[test]
    fn adding_a_scenic_only_manifest_entry_populates_the_same_selection_and_playback_catalog() {
        const EXTENDED: &[Landscape] = &include!(concat!(env!("OUT_DIR"), "/landscape_fixture.rs"));
        let extra = Landscape::lookup(EXTENDED, "extra-scenic").unwrap();
        assert_eq!(EXTENDED.len(), Landscape::ALL.len() + 1);
        assert_eq!(
            EXTENDED
                .iter()
                .filter(|v| v.family() == extra.family())
                .count(),
            1
        );
        assert!(Landscape::from_id(extra.id()).is_none());
        assert!((0..EXTENDED.len()).any(|seed| Landscape::shuffle_in(
            EXTENDED,
            Some(EXTENDED[0]),
            seed as u128
        ) == extra));
        assert_eq!(
            Landscape::shuffle_in(&[extra], Some(extra), 0).id(),
            extra.id()
        );
        assert!(decode(extra.0.poster).is_some());
        let frames = Frames::open(extra.0.motion.unwrap()).unwrap();
        assert!(decode(frames.at(frames.index(2, false)).unwrap()).is_some());
        assert_eq!(extra.0.fps, 8);
    }
    #[test]
    fn bundled_frames_decode_and_return_to_the_authored_poster() {
        for &view in Landscape::ALL {
            assert_eq!(Landscape::from_id(view.id()).unwrap().id(), view.id());
            assert!(
                !view.name().is_empty()
                    && !view.family().is_empty()
                    && !view.attribution().is_empty()
            );
            assert!(decode(view.0.poster).is_some());
            if let Some(pack) = view.0.motion {
                let frames = Frames::open(pack).unwrap();
                assert_eq!(frames.at(0).unwrap(), view.0.poster);
                assert_eq!(frames.index(frames.count, false), frames.count - 2);
                assert_eq!(frames.index(2 * (frames.count - 1), false), 0);
                for i in 0..frames.count {
                    assert!(frames.at(i).unwrap().starts_with(&[0xff, 0xd8]));
                }
                assert!(decode(frames.at(frames.count - 1).unwrap()).is_some());
            }
        }
    }
    #[test]
    fn blur_backdrop_smooths_edges_and_pads_clamped_border() {
        let mut raw = vec![0u8; 32 * 16 * 4];
        for y in 0..16 {
            for x in 0..32 {
                let off = (y * 32 + x) * 4;
                if x >= 16 {
                    raw[off..off + 4].copy_from_slice(&[240, 160, 80, 255]);
                } else {
                    raw[off + 3] = 255;
                }
            }
        }
        let img = image::RgbaImage::from_raw(32, 16, raw).unwrap();
        let source = RenderImage::new([image::Frame::new(img)]);
        let blurred = blur_backdrop(&source).unwrap();
        let size = blurred.size(0);
        assert_eq!((u32::from(size.width), u32::from(size.height)), (34, 18));
        let bytes = blurred.as_bytes(0).unwrap();
        let px = |x: usize, y: usize| -> &[u8] {
            let off = (y * 34 + x) * 4;
            &bytes[off..off + 4]
        };
        assert!(bytes.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        assert_eq!(px(0, 8), px(1, 8));
        assert_eq!(px(33, 8), px(32, 8));
        assert_eq!(px(17, 0), px(17, 1));
        assert_eq!(px(17, 17), px(17, 16));
        assert!(px(17, 8)[0] > 40 && px(17, 8)[0] < 200);
    }

    #[test]
    fn word_requires_a_complete_little_endian_prefix() {
        let bytes = [1, 2, 3, 4, 0xaa];
        assert_eq!(word(&bytes, 0), Some(0x0403_0201));
        assert_eq!(word(&bytes, 1), Some(0xaa04_0302));
        assert_eq!(word(&bytes, 2), None);
        assert_eq!(word(&bytes, usize::MAX), None);
        assert_eq!(word(&[], 0), None);
    }

    #[test]
    fn frame_packs_accept_two_to_1024_frames_and_reject_out_of_range_counts() {
        let minimum = frame_pack(&[b"a", b"b"]);
        let frames = Frames::open(&minimum).unwrap();
        assert_eq!(frames.count, 2);
        assert_eq!(frames.at(0), Some(b"a".as_slice()));
        assert_eq!(frames.at(1), Some(b"b".as_slice()));
        assert_eq!(frames.at(2), None);
        assert_eq!(frames.at(usize::MAX), None);

        let payload: Vec<&[u8]> = (0..1024).map(|_| b"x".as_slice()).collect();
        let maximum = frame_pack(&payload);
        let frames = Frames::open(&maximum).unwrap();
        assert_eq!(frames.count, 1024);
        assert_eq!(frames.at(1023), Some(b"x".as_slice()));
        assert_eq!(frames.at(1024), None);

        let mut too_many = vec![0u8; 8];
        too_many[..4].copy_from_slice(&1025u32.to_le_bytes());
        assert!(Frames::open(&too_many).is_none());
        for count in [0u32, 1] {
            let mut pack = frame_pack(&[]);
            pack[..4].copy_from_slice(&count.to_le_bytes());
            assert!(Frames::open(&pack).is_none(), "{count}");
        }
    }

    #[test]
    fn frame_packs_reject_truncated_headers_and_corrupt_offsets() {
        let pack = frame_pack(&[b"one", b"two"]);
        for length in 0..pack.len() {
            assert!(Frames::open(&pack[..length]).is_none(), "{length}");
        }
        assert!(Frames::open(&pack).is_some());

        let mut nonzero_start = pack.clone();
        table_word(&mut nonzero_start, 0, 1);
        assert!(Frames::open(&nonzero_start).is_none());

        for sentinel in [pack.len() as u32 - 1, pack.len() as u32 + 1] {
            let mut mismatched = pack.clone();
            table_word(&mut mismatched, 2, sentinel);
            assert!(Frames::open(&mismatched).is_none(), "{sentinel}");
        }

        let mut trailing = pack.clone();
        trailing.push(0);
        assert!(Frames::open(&trailing).is_none());
    }

    #[test]
    fn frame_packs_reject_empty_inverted_and_out_of_bounds_slices() {
        let mut equal = frame_pack(&[b"aaaa", b"bbbb"]);
        table_word(&mut equal, 1, 8);
        let frames = Frames::open(&equal).unwrap();
        assert_eq!(frames.at(0), Some(b"aaaabbbb".as_slice()));
        assert_eq!(frames.at(1), None);

        let mut beyond = frame_pack(&[b"aaaa", b"bbbb"]);
        table_word(&mut beyond, 1, 12);
        let frames = Frames::open(&beyond).unwrap();
        assert_eq!(frames.at(0), None);
        assert_eq!(frames.at(1), None);
    }

    #[test]
    fn wind_indexes_stay_in_bounds_and_repeat_at_the_loop_seam() {
        for count in [2usize, 3, 4, 5, 8, 1024] {
            let frames = Frames {
                table: &[],
                images: &[],
                count,
            };
            let cycle = (count - 1) * 2;
            for step in 0..cycle * 3 + 5 {
                assert_eq!(frames.index(step, true), step % count);
                let backward = frames.index(step, false);
                assert!(backward < count);
                assert_eq!(backward, frames.index(step + cycle, false));
            }
            assert_eq!(frames.index(count, true), 0);
            assert_eq!(frames.index(count * 7 + count - 1, true), count - 1);
            assert_eq!(frames.index(0, false), 0);
            assert_eq!(frames.index(count - 1, false), count - 1);
            assert_eq!(frames.index(cycle, false), 0);
            assert_eq!(frames.index(2 * cycle, false), 0);
        }
    }

    #[test]
    fn frame_deadline_aligns_to_the_cadence_and_never_underflows() {
        let due = Instant::now();
        for fps in 1..=60u8 {
            let period = Duration::from_secs_f64(1. / f64::from(fps));
            assert!(!period.is_zero(), "{fps}");
            let lates = [
                Duration::ZERO,
                Duration::from_nanos(1),
                period / 2,
                period.saturating_sub(Duration::from_nanos(1)),
                period,
                period + Duration::from_nanos(1),
                period * 3,
                period * 3 + period / 3,
                period * 500,
            ];
            for late in lates {
                let now = due + late;
                let skipped = late.as_nanos() / period.as_nanos();
                let (aligned, advance) = frame_deadline(due, now, period);
                assert_eq!(advance as u128, skipped + 1);
                assert_eq!(aligned, due + period * skipped as u32);
                assert!(aligned >= due && aligned <= now);
                assert_eq!(
                    aligned.saturating_duration_since(due).as_nanos() % period.as_nanos(),
                    0
                );

                let (step, next) = after_present(usize::MAX - 1, due, now, period);
                assert_eq!(step, (usize::MAX - 1).wrapping_add(skipped as usize));
                assert_eq!(next, (aligned + period).max(now + period / 2));
                let (plain, _) = after_present(7, due, now, period);
                assert_eq!(plain, 7 + skipped as usize);
            }
        }

        let period = Duration::from_millis(40);
        let early = due - period;
        assert_eq!(frame_deadline(due, early, period), (due, 1));
        assert_eq!(after_present(4, due, early, period), (4, due + period));
    }

    #[test]
    fn decode_refuses_empty_truncated_and_non_jpeg_assets() {
        assert!(decode(&[]).is_none());
        assert!(decode(b"\xff\xd8").is_none());
        assert!(decode(b"not a jpeg").is_none());
        assert!(decode(&[0u8; 1024]).is_none());
        for view in Landscape::ALL {
            let truncated = &view.0.poster[..view.0.poster.len().min(32)];
            assert!(decode(truncated).is_none(), "{}", view.id());
        }
    }

    #[test]
    fn decode_preserves_grayscale_jpegs_through_the_image_fallback() {
        use image::ImageEncoder;

        let mut gray = Vec::with_capacity(64);
        for y in 0..8u8 {
            for x in 0..8u8 {
                gray.push(x * 12 + y * 5);
            }
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 100)
            .write_image(&gray, 8, 8, image::ExtendedColorType::L8)
            .unwrap();
        let mut reference = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
            .unwrap()
            .into_rgba8();
        for pixel in reference.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let decoded = decode(&jpeg).unwrap();
        assert_eq!(decoded.as_bytes(0), Some(reference.as_raw().as_slice()));
    }

    #[test]
    fn corrupt_bundled_frame_packs_are_refused_as_a_whole() {
        assert!(Frames::open(&[]).is_none());
        assert!(Frames::open(&[0u8; 4096]).is_none());
        for view in Landscape::ALL {
            let Some(pack) = view.0.motion else {
                continue;
            };
            assert!(Frames::open(pack).is_some(), "{}", view.id());
            assert!(
                Frames::open(&pack[..pack.len() - 1]).is_none(),
                "{}",
                view.id()
            );
            assert!(decode(view.0.poster).is_some(), "{}", view.id());
        }
    }

    #[test]
    fn blur_backdrop_bounds_tiny_and_extreme_sources_without_seams() {
        for (width, height, expected_width, expected_height) in [
            (1u32, 1u32, 3u32, 3u32),
            (2, 1, 4, 3),
            (121, 1, 122, 3),
            (120, 1, 122, 3),
            (1, 120, 3, 122),
            (240, 3, 122, 3),
            (480, 240, 122, 62),
            (3, 240, 5, 242),
        ] {
            let source = solid(width, height, [32, 64, 128, 255]);
            let blurred = blur_backdrop(&source).unwrap();
            let size = blurred.size(0);
            assert_eq!(
                (u32::from(size.width), u32::from(size.height)),
                (expected_width, expected_height),
                "{width}x{height}"
            );
            let bytes = blurred.as_bytes(0).unwrap();
            assert_eq!(bytes.len(), (expected_width * expected_height * 4) as usize);
            assert!(bytes.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));

            let stride = expected_width as usize * 4;
            let bx = expected_width as usize - 2;
            let by = expected_height as usize - 2;
            let px = |x: usize, y: usize| -> &[u8] { &bytes[(y * stride + x * 4)..][..4] };
            for y in 1..=by {
                let row = y * stride;
                assert_eq!(&bytes[row..row + 4], &bytes[row + 4..row + 8]);
                let last = row + bx * 4;
                assert_eq!(&bytes[last..last + 4], &bytes[last + 4..last + 8]);
            }
            for x in 0..expected_width as usize {
                assert_eq!(px(x, 0), px(x, 1));
                assert_eq!(
                    px(x, expected_height as usize - 1),
                    px(x, expected_height as usize - 2)
                );
            }
            let interior = px(1, 1);
            for y in 1..=by {
                for x in 1..=bx {
                    assert_eq!(px(x, y), interior);
                }
            }
            let spread = |pixel: &[u8]| {
                let (low, high) = pixel[..3]
                    .iter()
                    .fold((255u8, 0u8), |(low, high), &channel| {
                        (low.min(channel), high.max(channel))
                    });
                high - low
            };
            assert!(spread(interior) > spread(&[32, 64, 128, 255]));
        }
    }

    #[test]
    fn blur_backdrop_refuses_zero_sized_sources() {
        let empty = RenderImage::new([image::Frame::new(image::RgbaImage::new(0, 0))]);
        assert!(blur_backdrop(&empty).is_none());
    }

    #[test]
    fn catalog_lookup_is_exact_and_selection_stays_in_family_and_bounds() {
        assert!(Landscape::ALL.len() >= 2);
        let ids: BTreeSet<_> = Landscape::ALL.iter().map(|view| view.id()).collect();
        assert_eq!(ids.len(), Landscape::ALL.len());
        let families: BTreeSet<_> = Landscape::ALL.iter().map(|view| view.family()).collect();
        assert!(families.len() >= 2);

        assert!(Landscape::from_id("").is_none());
        assert!(Landscape::from_id("not-a-landscape").is_none());
        let first = Landscape::ALL[0].id();
        assert!(Landscape::from_id(&first.to_uppercase()).is_none());
        assert!(Landscape::from_id(&first[..first.len() - 1]).is_none());

        for previous in Landscape::ALL {
            for seed in 0..Landscape::ALL.len() as u128 * 3 {
                let chosen = Landscape::shuffle(Some(*previous), seed);
                assert!(Landscape::from_id(chosen.id()).is_some_and(|view| view == chosen));
                assert_ne!(chosen.family(), previous.family());
                assert_eq!(chosen.id(), Landscape::shuffle(Some(*previous), seed).id());
            }
        }
        for seed in 0..Landscape::ALL.len() as u128 {
            assert_eq!(
                Landscape::shuffle(None, seed).id(),
                Landscape::ALL[(seed % Landscape::ALL.len() as u128) as usize].id()
            );
        }
    }

    #[test]
    fn shuffle_avoids_the_previous_family_and_falls_back_without_repeating() {
        static ALPHA: Scene = Scene {
            id: "alpha",
            family: "shared",
            name: "Alpha",
            attribution: "Carbon",
            poster: &[],
            motion: None,
            fps: 0,
            forward: false,
        };
        static BETA: Scene = Scene {
            id: "beta",
            family: "shared",
            name: "Beta",
            attribution: "Carbon",
            poster: &[],
            motion: None,
            fps: 0,
            forward: false,
        };
        static GAMMA: Scene = Scene {
            id: "gamma",
            family: "other",
            name: "Gamma",
            attribution: "Carbon",
            poster: &[],
            motion: None,
            fps: 0,
            forward: false,
        };
        let catalog = [Landscape(&ALPHA), Landscape(&BETA), Landscape(&GAMMA)];
        for previous in [None, Some(catalog[0]), Some(catalog[1]), Some(catalog[2])] {
            for seed in 0..16u128 {
                let chosen = Landscape::shuffle_in(&catalog, previous, seed);
                assert!(catalog.iter().any(|view| view.id() == chosen.id()));
                if let Some(previous) = previous {
                    assert_ne!(chosen.family(), previous.family());
                }
                assert_eq!(
                    chosen.id(),
                    Landscape::shuffle_in(&catalog, previous, seed).id()
                );
            }
        }

        let shared = [Landscape(&ALPHA), Landscape(&BETA)];
        for seed in 0..8u128 {
            assert_eq!(
                Landscape::shuffle_in(&shared, Some(shared[0]), seed).id(),
                "beta"
            );
            assert_eq!(
                Landscape::shuffle_in(&shared, Some(shared[1]), seed).id(),
                "alpha"
            );
        }
        let single = [Landscape(&GAMMA)];
        assert_eq!(Landscape::shuffle_in(&single, None, 0).id(), "gamma");
        assert_eq!(
            Landscape::shuffle_in(&single, Some(single[0]), 9).id(),
            "gamma"
        );
        for seed in 0..catalog.len() as u128 * 3 {
            assert_eq!(
                Landscape::shuffle_in(&catalog, None, seed).id(),
                catalog[seed as usize % catalog.len()].id()
            );
        }
    }

    #[test]
    fn source_credit_strips_only_the_renderer_suffix() {
        static CREDITED: Scene = Scene {
            id: "credited",
            family: "fixture",
            name: "Credited",
            attribution: "World by Author. Rendered in Fabric 1.21.1 with Sodium.",
            poster: &[],
            motion: None,
            fps: 0,
            forward: false,
        };
        static PLAIN: Scene = Scene {
            id: "plain",
            family: "fixture",
            name: "Plain",
            attribution: "Plain world credit.",
            poster: &[],
            motion: None,
            fps: 0,
            forward: false,
        };
        assert_eq!(Landscape(&CREDITED).source_credit(), "World by Author");
        assert_eq!(Landscape(&PLAIN).source_credit(), "Plain world credit.");

        for view in Landscape::ALL {
            let credit = view.source_credit();
            assert!(!credit.is_empty(), "{}", view.id());
            if view.attribution().contains(". Rendered in ") {
                assert!(!credit.contains("Rendered in"), "{}", view.id());
                assert!(credit.len() < view.attribution().len(), "{}", view.id());
            } else {
                assert_eq!(credit, view.attribution(), "{}", view.id());
            }
        }
    }

    #[test]
    fn catalog_playback_metadata_stays_within_the_supported_bounds() {
        for view in Landscape::ALL {
            assert!(!view.id().is_empty() && !view.name().is_empty());
            assert!(!view.family().is_empty() && !view.attribution().is_empty());
            assert!(view.0.poster.starts_with(&[0xff, 0xd8]), "{}", view.id());
            let Some(pack) = view.0.motion else {
                assert_eq!(view.0.fps, 0, "{}", view.id());
                assert!(!view.0.forward, "{}", view.id());
                continue;
            };
            assert!((1..=60).contains(&view.0.fps), "{}", view.id());
            let frames = Frames::open(pack).unwrap();
            assert!((2..=1024).contains(&frames.count), "{}", view.id());
            for index in [0, frames.count / 2, frames.count - 1] {
                let bytes = frames.at(index).unwrap();
                assert!(bytes.starts_with(&[0xff, 0xd8]), "{} {index}", view.id());
            }
        }
    }
}
