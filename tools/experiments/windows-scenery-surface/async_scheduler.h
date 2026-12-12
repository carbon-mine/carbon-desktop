// SPDX-License-Identifier: MPL-2.0
// Included after Experiment so both arms use its exact source, conversion and
// blit.
#pragma once
#include <array>
#include <cmath>
#include <commctrl.h>
#include <deque>
#include <psapi.h>
#include <vector>
#pragma comment(lib, "Comctl32.lib")

class AsyncScheduler {
  static constexpr size_t capacity = 4;
  static constexpr size_t slot_count = capacity + 1;
  struct Slot {
    ComPtr<ID3D11Texture2D> texture;
    ComPtr<ID3D11VideoProcessorOutputView> view;
  };
  struct Frame {
    unsigned sequence, epoch, slot;
    LONGLONG pts;
    ComPtr<ID3D11Texture2D> texture;
  };

  const std::wstring clip;
  const bool hold_landmarks;
  void (*wake_ui)();
  HWND hwnd{};
  std::mutex mutex;
  std::condition_variable change;
  bool paused = false, hidden = false, minimized = false, stop = false,
       primed = false;
  unsigned epoch = 1, frames = 0, paints = 0, decoded = 0, discarded = 0,
           underruns = 0;
  size_t high_water = 0;
  HRESULT failure = S_OK;
  std::deque<Frame> ready;
  std::deque<unsigned> available;
  Frame displayed{};
  LONGLONG origin_pts = -1;
  unsigned width = 0, height = 0;
  ComPtr<ID3D11Device> device;
  ComPtr<ID3D11DeviceContext> context;
  std::thread producer;
  Clock::time_point start{}, next{}, last{};
  std::vector<double> gaps;
  double max_consume_ms = 0;

  bool playing() const {
    return !stop && !paused && !hidden && !minimized && SUCCEEDED(failure);
  }

  void policy(const char *reason, bool pause_value, bool hide_value,
              bool mini_value) {
    {
      std::lock_guard lock(mutex);
      if (paused == pause_value && hidden == hide_value &&
          minimized == mini_value)
        return;
      const bool was = playing();
      paused = pause_value;
      hidden = hide_value;
      minimized = mini_value;
      if (was != playing()) {
        ++epoch;
        discarded += static_cast<unsigned>(ready.size());
        ready.clear();
        available.clear();
        primed = false;
        next = {};
        last = {};
      }
      std::fprintf(
          stderr,
          "policy=%s active=%u epoch=%u paused=%u hidden=%u minimized=%u "
          "presented=%u sequence=%u decoded=%u paints=%u\n",
          reason, playing(), epoch, paused, hidden, minimized, frames,
          displayed.sequence, decoded, paints);
    }
    change.notify_all();
    wake_ui();
  }

  // Only the owning window's messages call policy. An inactive, visible window
  // may still play.
  static LRESULT CALLBACK window_proc(HWND window, UINT message, WPARAM w,
                                      LPARAM l, UINT_PTR id, DWORD_PTR data) {
    auto &s = *reinterpret_cast<AsyncScheduler *>(data);
    if (message == WM_KEYDOWN && w == VK_SPACE && !(l & (1ll << 30))) {
      s.policy("space", !s.paused, s.hidden, s.minimized);
      return 0;
    }
    const auto result = DefSubclassProc(window, message, w, l);
    if (message == WM_SHOWWINDOW)
      s.policy("showwindow", s.paused, !w, !!IsIconic(window));
    else if (message == WM_SIZE)
      s.policy("size", s.paused, !IsWindowVisible(window), w == SIZE_MINIMIZED);
    else if (message == WM_WINDOWPOSCHANGED)
      s.policy("windowpos", s.paused, !IsWindowVisible(window),
               !!IsIconic(window));
    else if (message == WM_NCDESTROY) {
      RemoveWindowSubclass(window, window_proc, id);
      s.hwnd = nullptr;
    }
    return result;
  }

  void memory(const char *phase, unsigned version) {
    ComPtr<IDXGIDevice> dxgi;
    ComPtr<IDXGIAdapter> adapter;
    ComPtr<IDXGIAdapter3> budget;
    DXGI_QUERY_VIDEO_MEMORY_INFO local{}, nonlocal{};
    CHECK(device.As(&dxgi));
    CHECK(dxgi->GetAdapter(&adapter));
    CHECK(adapter.As(&budget));
    CHECK(budget->QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
                                       &local));
    CHECK(budget->QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
                                       &nonlocal));
    PROCESS_MEMORY_COUNTERS_EX mem{};
    mem.cb = sizeof(mem);
    if (!GetProcessMemoryInfo(GetCurrentProcess(),
                              reinterpret_cast<PROCESS_MEMORY_COUNTERS *>(&mem),
                              sizeof(mem)))
      throw Failure{HRESULT_FROM_WIN32(GetLastError()), "GetProcessMemoryInfo"};
    std::fprintf(stderr,
                 "memory=%s epoch=%u private_bytes=%llu gpu_local=%llu "
                 "gpu_nonlocal=%llu\n",
                 phase, version, (unsigned long long)mem.PrivateUsage,
                 local.CurrentUsage, nonlocal.CurrentUsage);
  }

  void produce_epoch(unsigned version, unsigned first_seq) {
    Experiment decode;
    decode.path = clip;
    decode.loop_trial = true;
    struct Shutdown {
      Experiment &state;
      ~Shutdown() {
        const bool started = state.mf_started;
        state = Experiment{};
        if (started)
          MFShutdown();
      }
    } shutdown{decode};
    decode.open(device.Get(), context.Get());
    if (decode.fps_num != 60 || decode.fps_den != 1)
      throw Failure{E_FAIL, "unqualified cadence"};
    decode.configure(width, height);
    std::array<Slot, slot_count> slots;
    slots[0] = {decode.converted, decode.output};
    D3D11_TEXTURE2D_DESC desc{};
    decode.converted->GetDesc(&desc);
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC view{};
    view.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
    for (size_t i = 1; i < slots.size(); ++i) {
      CHECK(device->CreateTexture2D(&desc, nullptr, &slots[i].texture));
      CHECK(decode.video->CreateVideoProcessorOutputView(
          slots[i].texture.Get(), decode.enumerator.Get(), &view,
          &slots[i].view));
    }
    const unsigned desired_index = first_seq % 1440;
    if (desired_index >= 120) {
      // Seek one qualified GOP before the target, then check every returned
      // PTS.
      PROPVARIANT position{};
      position.vt = VT_I8;
      position.hVal.QuadPart =
          (LONGLONG)(desired_index / 120 - 1) * 120 * 10000000 / 60;
      CHECK(decode.reader->SetCurrentPosition(GUID_NULL, position));
    }
    {
      std::lock_guard lock(mutex);
      if (epoch != version || !playing())
        return;
      for (unsigned i = 0; i < slots.size(); ++i)
        available.push_back(i);
    }
    unsigned sequence = first_seq;
    bool reached = false;
    for (;;) {
      unsigned slot;
      {
        std::unique_lock lock(mutex);
        change.wait(lock, [&] {
          return epoch != version || !playing() ||
                 (ready.size() < capacity && !available.empty());
        });
        if (epoch != version || !playing())
          return;
        slot = available.front();
        available.pop_front();
      }
      decode.converted = slots[slot].texture;
      decode.output = slots[slot].view;
      // Each new generation may discard preroll up to the exact requested
      // source index.
      for (;;) {
        decode.decode(context.Get());
        if (origin_pts == -1)
          origin_pts = decode.sample_time;
        const auto source_index =
            std::llround((decode.sample_time - origin_pts) * 60. / 10000000.);
        if (source_index < 0 || source_index >= 1440 ||
            (!reached && source_index > desired_index))
          throw Failure{E_UNEXPECTED, "resume PTS skipped target"};
        {
          std::lock_guard lock(mutex);
          ++decoded;
          if (epoch != version || !playing()) {
            ++discarded;
            return;
          }
        }
        if (!reached && (unsigned)source_index < desired_index)
          continue;
        if ((unsigned)source_index != sequence % 1440)
          throw Failure{E_UNEXPECTED, "discontinuous queued sequence"};
        if (!reached) {
          decode.frames = (unsigned)source_index + 1;
          reached = true;
        }
        break;
      }
      bool prefetched = false;
      {
        std::lock_guard lock(mutex);
        if (epoch != version || !playing()) {
          ++discarded;
          return;
        }
        ready.push_back({sequence++, version, slot, decode.sample_time,
                         slots[slot].texture});
        high_water = std::max(high_water, ready.size());
        prefetched = !primed && ready.size() == capacity;
      }
      if (prefetched) {
        memory("prefilled", version);
        wake_ui();
      }
    }
  }

  void work() {
    const HRESULT com = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    try {
      CHECK(com);
      while (true) {
        unsigned version, first_seq;
        {
          std::unique_lock lock(mutex);
          change.wait(lock, [&] { return stop || playing(); });
          if (stop)
            break;
          version = epoch;
          first_seq = frames ? displayed.sequence + 1 : 0;
        }
        produce_epoch(version, first_seq);
        context->Flush();
        memory("retired", version);
        std::lock_guard lock(mutex);
        std::fprintf(stderr, "retired=%u decoded=%u presented=%u queued=%zu\n",
                     version, decoded, frames, ready.size());
      }
    } catch (const Failure &f) {
      std::lock_guard lock(mutex);
      failure = f.hr;
      std::fprintf(stderr, "surface_error=%08lx operation=%s\n",
                   (unsigned long)f.hr, f.operation);
    }
    if (SUCCEEDED(com))
      CoUninitialize();
  }

public:
  AsyncScheduler(const wchar_t *file, bool held, void (*wake)())
      : clip(file), hold_landmarks(held), wake_ui(wake) {}
  bool active() {
    std::lock_guard lock(mutex);
    return playing();
  }
  bool watch(HWND window) {
    DWORD pid = 0;
    if (!window || !GetWindowThreadProcessId(window, &pid) ||
        pid != GetCurrentProcessId())
      return false;
    hwnd = window;
    return SetWindowSubclass(hwnd, window_proc, 1,
                             reinterpret_cast<DWORD_PTR>(this));
  }
  HRESULT paint(ID3D11Device *graphics, ID3D11DeviceContext *ctx,
                ID3D11Texture2D *back, const int *bounds,
                const int *clip_rect) {
    if (!device) {
      if (bounds[2] <= bounds[0] || bounds[3] <= bounds[1])
        return S_OK;
      device = graphics;
      context = ctx;
      width = bounds[2] - bounds[0];
      height = bounds[3] - bounds[1];
      ComPtr<ID3D10Multithread> mt;
      CHECK(context.As(&mt));
      mt->SetMultithreadProtected(TRUE);
      start = Clock::now();
      producer = std::thread([this] { work(); });
    }
    if (device.Get() != graphics || (int)width != bounds[2] - bounds[0] ||
        (int)height != bounds[3] - bounds[1])
      return E_UNEXPECTED;
    const auto now = Clock::now();
    ComPtr<ID3D11Texture2D> image;
    {
      std::lock_guard lock(mutex);
      if (FAILED(failure))
        return failure;
      if (playing() && now >= next) {
        if (!ready.empty() && (primed || ready.size() == capacity)) {
          if (displayed.texture && displayed.epoch == epoch)
            available.push_back(displayed.slot);
          displayed = std::move(ready.front());
          ready.pop_front();
          ++frames;
          const unsigned index = displayed.sequence % 1440;
          const double gap =
              last == Clock::time_point{}
                  ? 0.
                  : std::chrono::duration<double, std::milli>(now - last)
                        .count();
          if (gap > 0)
            gaps.push_back(gap);
          if (!primed || index < 2 || index >= 1438) {
            std::fprintf(
                stderr, "loop=%u index=%u pts=%lld ready_ms=%.3f gap_ms=%.3f\n",
                displayed.sequence / 1440, index, displayed.pts,
                std::chrono::duration<double, std::milli>(now - start).count(),
                gap);
            if (!primed)
              std::fprintf(stderr, "resume=%u sequence=%u queued=%zu\n", epoch,
                           displayed.sequence, ready.size());
          }
          if (!primed)
            next = now;
          primed = true;
          last = now;
          const auto period = std::chrono::nanoseconds(1000000000ll / 60);
          next += period;
          if (next < now)
            next = now + period;
          if (hold_landmarks && (index == 0 || index == 1439))
            next = now + std::chrono::milliseconds(1100);
          change.notify_one();
        } else if (primed)
          ++underruns;
      }
      image = displayed.texture;
    }
    if (image && Experiment::blit(ctx, back, image.Get(), bounds, clip_rect))
      ++paints;
    max_consume_ms = std::max(
        max_consume_ms,
        std::chrono::duration<double, std::milli>(Clock::now() - now).count());
    return S_OK;
  }
  ~AsyncScheduler() {
    if (hwnd)
      RemoveWindowSubclass(hwnd, window_proc, 1);
    {
      std::lock_guard lock(mutex);
      stop = true;
      ++epoch;
      ready.clear();
      available.clear();
    }
    change.notify_all();
    if (producer.joinable())
      producer.join();
    std::sort(gaps.begin(), gaps.end());
    auto percentile = [&](double fraction) {
      return gaps.empty() ? 0. : gaps[(size_t)((gaps.size() - 1) * fraction)];
    };
    std::fprintf(
        stderr,
        "async_stats high_water=%zu slots=%zu underrun_paints=%u decoded=%u "
        "discarded=%u p50_ms=%.3f p95_ms=%.3f max_consume_ms=%.3f\n",
        high_water, slot_count, underruns, decoded, discarded, percentile(.5),
        percentile(.95), max_consume_ms);
    std::fprintf(stderr,
                 "frames=%u paints=%u readbacks=0 logical_transfer_bytes=0\n",
                 frames, paints);
  }
};
