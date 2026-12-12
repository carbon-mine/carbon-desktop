/* SPDX-License-Identifier: MPL-2.0 */
//! macOS AppKit adapter lifecycle checks for the native accessibility bridge.
//!
//! Run with `cargo test -p carbon-desktop-gpui --test macos_accessibility` on
//! macOS. The target uses `harness = false` because AppKit is main-thread only:
//! the checks run sequentially from `main` on the process main thread. On other
//! platforms there is nothing to check and the binary succeeds.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    macos::run()
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    std::process::ExitCode::SUCCESS
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{
        cell::Cell,
        ffi::c_void,
        panic::{self, AssertUnwindSafe},
        process::ExitCode,
        rc::Rc,
    };

    use accesskit::{
        ActionHandler, ActionRequest, ActivationHandler, Node, NodeId, Role, TreeId, TreeInfo,
        TreeUpdate,
    };
    use accesskit_macos::SubclassingAdapter;
    use objc2::MainThreadMarker;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSApplication, NSBackingStoreType, NSResponder, NSView, NSWindow, NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    #[derive(Default)]
    struct HandlerEvents {
        tree_requested: Cell<bool>,
        dropped: Cell<bool>,
    }

    struct NoTree(Rc<HandlerEvents>);

    impl ActivationHandler for NoTree {
        fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
            self.0.tree_requested.set(true);
            None
        }
    }

    impl Drop for NoTree {
        fn drop(&mut self) {
            self.0.dropped.set(true);
        }
    }

    struct NoActions;

    impl ActionHandler for NoActions {
        fn do_action(&mut self, _request: ActionRequest) {}
    }

    fn tree_update() -> TreeUpdate {
        TreeUpdate {
            nodes: vec![(NodeId(0), Node::new(Role::Window))],
            tree: Some(TreeInfo::new(NodeId(0))),
            focus: NodeId(0),
            tree_id: TreeId::ROOT,
        }
    }

    fn main_thread() -> MainThreadMarker {
        MainThreadMarker::new().expect("AppKit checks run on the main thread")
    }

    // Production creates the window hidden, attaches, then activates it.
    fn new_window() -> Retained<NSWindow> {
        let mtm = main_thread();
        // The application singleton must exist before any window is created.
        let _app = NSApplication::sharedApplication(mtm);
        unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                mtm.alloc::<NSWindow>(),
                NSRect::new(NSPoint::new(0., 0.), NSSize::new(320., 240.)),
                NSWindowStyleMask::empty(),
                NSBackingStoreType::Buffered,
                false,
            )
        }
    }

    // KVO overrides the `class` method to hide its own subclass.
    fn class_name(view: &NSView) -> String {
        let object: &AnyObject = view;
        object.class().name().to_string_lossy().into_owned()
    }

    fn attach(window: &NSWindow) -> (SubclassingAdapter, Rc<HandlerEvents>) {
        let events = Rc::new(HandlerEvents::default());
        let adapter = unsafe {
            SubclassingAdapter::for_window(
                (window as *const NSWindow).cast_mut().cast::<c_void>(),
                NoTree(Rc::clone(&events)),
                NoActions,
            )
        };
        (adapter, events)
    }

    fn query_content_view(window: &NSWindow, events: &HandlerEvents) {
        let content = window.contentView().expect("NSWindow has a content view");
        let _: *mut AnyObject = unsafe { msg_send![&*content, accessibilityChildren] };
        assert!(
            events.tree_requested.get(),
            "querying the content view must request the tree"
        );
    }

    fn a_hidden_window_accepts_the_adapter() {
        let window = new_window();
        let content = window.contentView().expect("NSWindow has a content view");
        let drawing = NSView::new(main_thread());
        content.addSubview(&drawing);
        // GPUI makes its drawing view first responder before the launcher
        // builds, and AppKit observes the first responder with KVO.
        let responder: &NSResponder = &drawing;
        window.makeFirstResponder(Some(responder));
        let original = class_name(&content);
        // The window was never shown or focused: attach happens first.
        let (adapter, _) = attach(&window);
        assert_ne!(class_name(&content), original);
        drop(adapter);
        assert_eq!(class_name(&content), original);
    }

    fn querying_the_content_view_requests_the_tree() {
        let window = new_window();
        let (adapter, events) = attach(&window);
        assert!(!events.tree_requested.get());
        query_content_view(&window, &events);
        drop(adapter);
    }

    fn dropping_restores_the_class_and_releases_the_handlers() {
        let window = new_window();
        let content = window.contentView().expect("NSWindow has a content view");
        let original = class_name(&content);
        let (adapter, events) = attach(&window);
        assert_ne!(class_name(&content), original);
        drop(adapter);
        assert_eq!(class_name(&content), original);
        assert!(events.dropped.get());
    }

    fn an_inactive_adapter_does_not_build_a_tree() {
        let window = new_window();
        let (mut adapter, _) = attach(&window);
        assert!(
            adapter
                .update_if_active(|| unreachable!("an inactive adapter must not build a tree"))
                .is_none()
        );
        if let Some(events) = adapter.update_view_focus_state(true) {
            events.raise();
        }
        drop(adapter);
    }

    fn an_initialized_adapter_raises_update_and_focus_events() {
        let window = new_window();
        let (mut adapter, events) = attach(&window);
        // NoTree returns no initial tree, so the adapter holds a placeholder
        // and accepts the first full tree from update_if_active. The host
        // view is not focused yet, so AccessKit defers the focus event and
        // the first update reports no events even though the tree is
        // accepted.
        query_content_view(&window, &events);
        let _ = adapter.update_if_active(tree_update);
        // Only an active adapter reports focus changes, so this both proves
        // the placeholder accepted the full tree and raises the deferred
        // focus event.
        let Some(queued) = adapter.update_view_focus_state(true) else {
            panic!("an initialized adapter reports focus changes");
        };
        queued.raise();
        // A later update runs against the accepted tree, not a new
        // placeholder.
        let Some(queued) = adapter.update_if_active(tree_update) else {
            panic!("an active adapter raises update events");
        };
        queued.raise();
        drop(adapter);
    }

    fn an_observed_view_is_rejected() {
        // AppKit observes the first responder with key-value observing. The
        // production attach point is the content view because GPUI's drawing
        // view is already first responder when the launcher builds.
        let view = NSView::new(main_thread());
        let observer = NSString::from_str("carbon-accessibility-test");
        let key_path = NSString::from_str("nextResponder");
        let context: *mut c_void = std::ptr::null_mut();
        let _: () = unsafe {
            msg_send![&*view, addObserver: &*observer, forKeyPath: &*key_path, options: 0usize, context: context]
        };
        let result = panic::catch_unwind(AssertUnwindSafe(|| unsafe {
            SubclassingAdapter::new(
                (&*view as *const NSView).cast_mut().cast::<c_void>(),
                NoTree(Rc::new(HandlerEvents::default())),
                NoActions,
            )
        }));
        assert!(result.is_err(), "an observed view must be rejected");
        let _: () =
            unsafe { msg_send![&*view, removeObserver: &*observer, forKeyPath: &*key_path] };
    }

    pub fn run() -> ExitCode {
        a_hidden_window_accepts_the_adapter();
        querying_the_content_view_requests_the_tree();
        dropping_restores_the_class_and_releases_the_handlers();
        an_inactive_adapter_does_not_build_a_tree();
        an_initialized_adapter_raises_update_and_focus_events();
        an_observed_view_is_rejected();
        println!("macos_accessibility: 6 checks passed");
        ExitCode::SUCCESS
    }
}
