/* SPDX-License-Identifier: MPL-2.0 */
//! Native macOS accessibility adapter lifecycle.
//!
//! AccessKit owns the `NSAccessibility` overrides. This module only decides
//! which AppKit view is subclassed and when adapter events may be raised, so
//! the lifecycle is testable without a running VoiceOver session.

use std::ffi::c_void;

use accesskit::{ActionHandler, ActivationHandler, TreeUpdate};
use accesskit_macos::{QueuedEvents, SubclassingAdapter};
use gpui::Window;

/// One AppKit accessibility adapter for one GPUI top-level window.
pub(crate) struct MacAdapter {
    adapter: SubclassingAdapter,
}

impl MacAdapter {
    /// Attach to the window's content view, not GPUI's drawing view.
    ///
    /// GPUI makes its drawing view first responder before the launcher build
    /// closure runs, and AppKit observes the first responder with key-value
    /// observing. AccessKit rejects a view that is already observed, so the
    /// content view is the attach point. Callers must create the window hidden
    /// (no `show` or `focus`) and activate it only after this returns.
    pub(crate) fn attach(
        window: &Window,
        activation: impl 'static + ActivationHandler,
        actions: impl 'static + ActionHandler,
    ) -> Self {
        use objc2::rc::Retained;
        use objc2_app_kit::NSView;
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        let handle =
            HasWindowHandle::window_handle(window).expect("GPUI AppKit window has a native handle");
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            unreachable!("GPUI macOS window has an AppKit handle");
        };
        // SAFETY: GPUI owns the drawing view for the lifetime of the window.
        let view = unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() };
        let native_window = view.window().expect("GPUI view is attached to an NSWindow");
        let window_ptr = Retained::as_ptr(&native_window).cast_mut().cast::<c_void>();
        // SAFETY: the NSWindow outlives the adapter, which retains the content
        // view and restores its class when dropped.
        let adapter = unsafe { SubclassingAdapter::for_window(window_ptr, activation, actions) };
        Self { adapter }
    }

    /// Apply a tree update once AppKit has initialized the accessibility tree.
    ///
    /// The caller must raise the returned events after dropping its borrow of
    /// the adapter.
    pub(crate) fn update_if_active(
        &mut self,
        update: impl FnOnce() -> TreeUpdate,
    ) -> Option<QueuedEvents> {
        self.adapter.update_if_active(update)
    }

    /// Report whether the window is active to the adapter.
    ///
    /// The caller must raise the returned events after dropping its borrow of
    /// the adapter.
    pub(crate) fn update_view_focus(&mut self, focused: bool) -> Option<QueuedEvents> {
        self.adapter.update_view_focus_state(focused)
    }
}
