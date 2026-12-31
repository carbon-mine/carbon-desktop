// SPDX-License-Identifier: MPL-2.0
use crate::account::{Control, Dialog};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{
    define_class, msg_send, sel, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSBackingStoreType, NSButton, NSFont, NSLayoutAttribute,
    NSLayoutConstraint, NSMenu, NSMenuItem, NSModalPanelRunLoopMode, NSModalResponseStop,
    NSPasteboard, NSPasteboardTypeString, NSPopUpButton, NSResponder, NSStackView,
    NSStackViewGravity, NSTextField, NSUserInterfaceLayoutOrientation, NSView, NSWindow,
    NSWindowDelegate, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_foundation::{
    ns_string, NSArray, NSEdgeInsets, NSInteger, NSNotification, NSPoint, NSRect, NSRunLoop,
    NSSize, NSString, NSTimer,
};
use std::cell::{Cell, RefCell};
use tauri::WebviewWindow;
use uuid::Uuid;

const WINDOW_WIDTH: f64 = 490.0;
const PADDING_X: f64 = 20.0;
const CONTENT_WIDTH: f64 = WINDOW_WIDTH - PADDING_X * 2.0;
const MIN_CONTENT_HEIGHT: f64 = 120.0;
const POLL_INTERVAL_SECS: f64 = 0.25;

struct CoordinatorIvars {
    account: RefCell<Option<Dialog>>,
    rows: RefCell<Vec<(Uuid, String)>>,
    controls: Cell<[Option<Control>; 5]>,
    rendering: Cell<bool>,
    modal_active: Cell<bool>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    window: Retained<NSWindow>,
    root: Retained<NSStackView>,
    heading: Retained<NSTextField>,
    message: Retained<NSTextField>,
    code: Retained<NSTextField>,
    saved: Retained<NSTextField>,
    accounts: Retained<NSPopUpButton>,
    secondary_row: Retained<NSStackView>,
    buttons: [Retained<NSButton>; 5],
    close: Retained<NSButton>,
}

define_class!(
    // SAFETY:
    // - `NSObject` has no subclassing requirements.
    // - `Coordinator` does not implement `Drop`; teardown is driven deterministically
    //   by `CleanupGuard` before `show_accounts` returns.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = CoordinatorIvars]
    struct Coordinator;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for Coordinator {}

    impl Coordinator {
        #[unsafe(method(onAction:))]
        fn on_action(&self, sender: &NSButton) {
            let Ok(index) = usize::try_from(sender.tag()) else {
                return;
            };
            let Some(Control(_, action)) = self.ivars().controls.get().get(index).copied().flatten()
            else {
                return;
            };
            {
                let mut slot = self.ivars().account.borrow_mut();
                let Some(account) = slot.as_mut() else {
                    return;
                };
                account.perform(action, copy_code);
            }
            self.render();
        }

        #[unsafe(method(onSelect:))]
        fn on_select(&self, sender: &NSPopUpButton) {
            if self.ivars().rendering.get() {
                return;
            }
            let Ok(index) = usize::try_from(sender.indexOfSelectedItem()) else {
                return;
            };
            let selected = self.ivars().rows.borrow().get(index).map(|(id, _)| *id);
            let Some(id) = selected else {
                return;
            };
            {
                let mut slot = self.ivars().account.borrow_mut();
                let Some(account) = slot.as_mut() else {
                    return;
                };
                account.select(id);
            }
            self.render();
        }

        #[unsafe(method(onClose:))]
        fn on_close(&self, _sender: Option<&AnyObject>) {
            self.try_dismiss();
        }

        #[unsafe(method(onTick:))]
        fn on_tick(&self, _timer: &NSTimer) {
            let changed = {
                let mut slot = self.ivars().account.borrow_mut();
                let Some(account) = slot.as_mut() else {
                    return;
                };
                account.refresh()
            };
            if changed {
                self.render();
            }
        }
    }

    // SAFETY: `NSWindowDelegate` has no safety requirements.
    unsafe impl NSWindowDelegate for Coordinator {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _sender: &NSWindow) -> bool {
            self.try_dismiss()
        }

        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            self.invalidate_timer();
            self.stop_modal();
        }
    }
);

struct RenderGuard<'a>(&'a Cell<bool>);

impl Drop for RenderGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

struct Snapshot {
    heading: &'static str,
    message: String,
    code: Option<String>,
    rows: Vec<(Uuid, String)>,
    selected: Option<Uuid>,
    confirming: bool,
    controls: [Option<Control>; 5],
}

impl Coordinator {
    fn new(mtm: MainThreadMarker, account: Dialog) -> Retained<Self> {
        let heading = NSTextField::labelWithString(ns_string!(""), mtm);
        heading.setFont(Some(&NSFont::boldSystemFontOfSize(15.0)));
        heading.setTranslatesAutoresizingMaskIntoConstraints(false);

        let message = NSTextField::wrappingLabelWithString(ns_string!(""), mtm);
        message.setEditable(false);
        message.setSelectable(true);
        message.setPreferredMaxLayoutWidth(CONTENT_WIDTH);
        message.setTranslatesAutoresizingMaskIntoConstraints(false);

        let code = NSTextField::labelWithString(ns_string!(""), mtm);
        code.setEditable(false);
        code.setSelectable(true);
        code.setTranslatesAutoresizingMaskIntoConstraints(false);
        if let Some(font) = NSFont::userFixedPitchFontOfSize(13.0) {
            code.setFont(Some(&font));
        }

        let saved = NSTextField::labelWithString(ns_string!("Saved accounts"), mtm);
        saved.setTranslatesAutoresizingMaskIntoConstraints(false);

        let accounts = NSPopUpButton::initWithFrame_pullsDown(
            mtm.alloc::<NSPopUpButton>(),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(CONTENT_WIDTH, 26.0)),
            false,
        );
        accounts.setTranslatesAutoresizingMaskIntoConstraints(false);
        accounts.setAccessibilityLabel(Some(ns_string!("Saved accounts")));

        let buttons: [Retained<NSButton>; 5] = std::array::from_fn(|index| {
            // SAFETY: Action and target are assigned to `Coordinator` below before display.
            let button =
                unsafe { NSButton::buttonWithTitle_target_action(ns_string!(""), None, None, mtm) };
            button.setTag(index as NSInteger);
            button.setTranslatesAutoresizingMaskIntoConstraints(false);
            button
        });

        // SAFETY: Action and target are assigned to `Coordinator` below before display.
        let close = unsafe {
            NSButton::buttonWithTitle_target_action(ns_string!("Close"), None, None, mtm)
        };
        close.setKeyEquivalent(ns_string!("\u{1b}"));
        close.setTranslatesAutoresizingMaskIntoConstraints(false);

        let empty = NSArray::<NSView>::from_slice(&[]);
        let secondary_row = NSStackView::stackViewWithViews(&empty, mtm);
        secondary_row.setOrientation(NSUserInterfaceLayoutOrientation::Horizontal);
        secondary_row.setAlignment(NSLayoutAttribute::CenterY);
        secondary_row.setSpacing(8.0);
        secondary_row.setDetachesHiddenViews(true);
        secondary_row.setTranslatesAutoresizingMaskIntoConstraints(false);
        for button in &buttons[1..] {
            secondary_row.addView_inGravity(button, NSStackViewGravity::Leading);
        }

        let action_row = NSStackView::stackViewWithViews(&empty, mtm);
        action_row.setOrientation(NSUserInterfaceLayoutOrientation::Horizontal);
        action_row.setAlignment(NSLayoutAttribute::CenterY);
        action_row.setSpacing(8.0);
        action_row.setDetachesHiddenViews(true);
        action_row.setTranslatesAutoresizingMaskIntoConstraints(false);
        action_row.addView_inGravity(&close, NSStackViewGravity::Trailing);
        action_row.addView_inGravity(&buttons[0], NSStackViewGravity::Trailing);

        let root = NSStackView::stackViewWithViews(&empty, mtm);
        root.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        root.setAlignment(NSLayoutAttribute::Leading);
        root.setSpacing(10.0);
        root.setEdgeInsets(NSEdgeInsets {
            top: 18.0,
            left: PADDING_X,
            bottom: 16.0,
            right: PADDING_X,
        });
        root.setDetachesHiddenViews(true);
        root.setTranslatesAutoresizingMaskIntoConstraints(false);
        root.addView_inGravity(&heading, NSStackViewGravity::Top);
        root.addView_inGravity(&message, NSStackViewGravity::Top);
        root.addView_inGravity(&code, NSStackViewGravity::Top);
        root.addView_inGravity(&saved, NSStackViewGravity::Top);
        root.addView_inGravity(&accounts, NSStackViewGravity::Top);
        root.addView_inGravity(&secondary_row, NSStackViewGravity::Top);
        root.addView_inGravity(&action_row, NSStackViewGravity::Top);

        // SAFETY: `setReleasedWhenClosed(false)` is called immediately below so `Retained<NSWindow>`
        // owns the sole release when dropped.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WINDOW_WIDTH, 200.0)),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // SAFETY: Required when managing an `NSWindow` outside an `NSWindowController`.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(ns_string!("Minecraft accounts"));

        let content = window
            .contentView()
            .expect("NSWindow must have a content view");
        content.addSubview(&root);

        // Use self-width constraints on stack children so `detachesHiddenViews` never drops
        // cross-view constraints when views hide and reappear across dialog states.
        let constraints = NSArray::from_slice(&[
            &*root
                .topAnchor()
                .constraintEqualToAnchor(&content.topAnchor()),
            &*root
                .bottomAnchor()
                .constraintEqualToAnchor(&content.bottomAnchor()),
            &*root
                .leadingAnchor()
                .constraintEqualToAnchor(&content.leadingAnchor()),
            &*root
                .trailingAnchor()
                .constraintEqualToAnchor(&content.trailingAnchor()),
            &*root.widthAnchor().constraintEqualToConstant(WINDOW_WIDTH),
            &*heading
                .widthAnchor()
                .constraintEqualToConstant(CONTENT_WIDTH),
            &*message
                .widthAnchor()
                .constraintEqualToConstant(CONTENT_WIDTH),
            &*code.widthAnchor().constraintEqualToConstant(CONTENT_WIDTH),
            &*saved.widthAnchor().constraintEqualToConstant(CONTENT_WIDTH),
            &*accounts
                .widthAnchor()
                .constraintEqualToConstant(CONTENT_WIDTH),
            &*secondary_row
                .widthAnchor()
                .constraintEqualToConstant(CONTENT_WIDTH),
            &*action_row
                .widthAnchor()
                .constraintEqualToConstant(CONTENT_WIDTH),
        ]);
        NSLayoutConstraint::activateConstraints(&constraints);

        let this = Self::alloc(mtm).set_ivars(CoordinatorIvars {
            account: RefCell::new(Some(account)),
            rows: RefCell::new(Vec::new()),
            controls: Cell::new([None; 5]),
            rendering: Cell::new(false),
            modal_active: Cell::new(false),
            timer: RefCell::new(None),
            window,
            root,
            heading,
            message,
            code,
            saved,
            accounts,
            secondary_row,
            buttons,
            close,
        });
        // SAFETY: `NSObject`'s `init` takes no arguments and initializes the superclass.
        let coordinator: Retained<Self> = unsafe { msg_send![super(this), init] };

        let target: &AnyObject = coordinator.as_super().as_super();
        for button in &coordinator.ivars().buttons {
            // SAFETY: `Coordinator` implements `onAction:` with a matching `&NSButton` parameter.
            unsafe {
                button.setTarget(Some(target));
                button.setAction(Some(sel!(onAction:)));
            }
        }
        // SAFETY: `Coordinator` implements `onSelect:` with a matching `&NSPopUpButton` parameter.
        unsafe {
            coordinator.ivars().accounts.setTarget(Some(target));
            coordinator
                .ivars()
                .accounts
                .setAction(Some(sel!(onSelect:)));
        }
        // SAFETY: `Coordinator` implements `onClose:` with a matching `Option<&AnyObject>` parameter.
        unsafe {
            coordinator.ivars().close.setTarget(Some(target));
            coordinator.ivars().close.setAction(Some(sel!(onClose:)));
        }
        coordinator
            .ivars()
            .window
            .setDelegate(Some(ProtocolObject::from_ref(&*coordinator)));
        coordinator
            .ivars()
            .window
            .setInitialFirstResponder(Some(&coordinator.ivars().close));
        coordinator
    }

    fn snapshot(&self) -> Option<Snapshot> {
        let slot = self.ivars().account.borrow();
        let account = slot.as_ref()?;
        Some(Snapshot {
            heading: account.heading(),
            message: account.message(),
            code: account.code().map(str::to_owned),
            rows: account.rows(),
            selected: account.selected,
            confirming: account.confirming(),
            controls: account.controls().slots(),
        })
    }

    fn render(&self) {
        let Some(state) = self.snapshot() else {
            return;
        };
        let ivars = self.ivars();
        ivars.rendering.set(true);
        let _guard = RenderGuard(&ivars.rendering);

        ivars
            .heading
            .setStringValue(&NSString::from_str(state.heading));
        ivars
            .message
            .setStringValue(&NSString::from_str(&state.message));

        if let Some(code) = state.code.as_deref() {
            let line = format!("Microsoft sign-in code: {code}");
            ivars.code.setStringValue(&NSString::from_str(&line));
            ivars.code.setHidden(false);
        } else {
            ivars.code.abortEditing();
            if is_first_responder(&ivars.window, &ivars.code) {
                ivars.window.makeFirstResponder(Some(&ivars.close));
            }
            ivars.code.setStringValue(ns_string!(""));
            ivars.code.setHidden(true);
        }

        let rows_changed = state.rows != *ivars.rows.borrow();
        if rows_changed {
            let mtm = self.mtm();
            let menu = match ivars.accounts.menu() {
                Some(existing) => existing,
                None => {
                    let created = NSMenu::initWithTitle(mtm.alloc::<NSMenu>(), ns_string!(""));
                    ivars.accounts.setMenu(Some(&created));
                    created
                }
            };
            // Populate via NSMenu directly because NSPopUpButton::addItemWithTitle
            // deduplicates identical display names, which would desync UUID indices.
            menu.removeAllItems();
            for (_, text) in &state.rows {
                let title = NSString::from_str(text);
                // SAFETY: Selector is None; selection changes are handled by the popup button.
                let item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        mtm.alloc::<NSMenuItem>(),
                        &title,
                        None,
                        ns_string!(""),
                    )
                };
                menu.addItem(&item);
            }
            *ivars.rows.borrow_mut() = state.rows;
        }

        let has_rows = !ivars.rows.borrow().is_empty();
        if !has_rows && is_first_responder(&ivars.window, &ivars.accounts) {
            ivars.window.makeFirstResponder(Some(&ivars.close));
        }
        ivars.saved.setHidden(!has_rows);
        ivars.accounts.setHidden(!has_rows);
        if has_rows {
            let selected_index = ivars
                .rows
                .borrow()
                .iter()
                .position(|(id, _)| Some(*id) == state.selected);
            ivars
                .accounts
                .selectItemAtIndex(selected_index.map_or(-1, |idx| idx as NSInteger));
            ivars.accounts.synchronizeTitleAndSelectedItem();
        }

        ivars.close.setTitle(if state.confirming {
            ns_string!("Back")
        } else {
            ns_string!("Close")
        });

        ivars.controls.set(state.controls);
        for (button, control) in ivars.buttons.iter().zip(state.controls) {
            if let Some(Control(label, _)) = control {
                button.setTitle(&NSString::from_str(label));
                button.setHidden(false);
            } else {
                if is_first_responder(&ivars.window, button) {
                    ivars.window.makeFirstResponder(Some(&ivars.close));
                }
                button.setHidden(true);
            }
        }
        let any_secondary = state.controls[1..].iter().any(Option::is_some);
        ivars.secondary_row.setHidden(!any_secondary);

        self.fit_window_height();
    }

    fn fit_window_height(&self) {
        let ivars = self.ivars();
        ivars.root.layoutSubtreeIfNeeded();
        let fitting = ivars.root.fittingSize();
        if fitting.width <= 0.0 || fitting.height <= 0.0 {
            return;
        }
        let previous = ivars.window.frame();
        let top = previous.origin.y + previous.size.height;
        let target = NSSize::new(
            fitting.width.max(WINDOW_WIDTH),
            fitting.height.max(MIN_CONTENT_HEIGHT),
        );
        ivars.window.setContentSize(target);
        let updated = ivars.window.frame();
        ivars
            .window
            .setFrameOrigin(NSPoint::new(previous.origin.x, top - updated.size.height));
        ivars.window.layoutIfNeeded();
    }

    fn position_over_owner(&self, owner: &NSWindow) {
        let window = &self.ivars().window;
        let parent = owner.frame();
        let child = window.frame();
        if parent.size.width > 0.0 && parent.size.height > 0.0 {
            let x = parent.origin.x + (parent.size.width - child.size.width) * 0.5;
            let y = parent.origin.y + (parent.size.height - child.size.height) * 0.5;
            window.setFrameOrigin(NSPoint::new(x, y));
        } else {
            window.center();
        }
    }

    fn start_timer(&self) {
        let target: &AnyObject = self.as_super().as_super();
        // SAFETY: `Coordinator` implements `onTick:` with a matching `&NSTimer` parameter.
        // The timer is always invalidated in `CleanupGuard::drop` to break the retain cycle.
        let timer = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                POLL_INTERVAL_SECS,
                target,
                sel!(onTick:),
                None,
                true,
            )
        };
        // Schedule only in `NSModalPanelRunLoopMode` so polling runs during `runModalForWindow:`
        // without rebuilding the popup menu underneath an open `NSEventTrackingRunLoopMode` menu.
        // SAFETY: `timer` is valid and `NSModalPanelRunLoopMode` is a static AppKit run-loop mode.
        unsafe {
            NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSModalPanelRunLoopMode);
        }
        *self.ivars().timer.borrow_mut() = Some(timer);
    }

    fn invalidate_timer(&self) {
        if let Some(timer) = self.ivars().timer.borrow_mut().take() {
            timer.invalidate();
        }
    }

    fn stop_modal(&self) {
        if self.ivars().modal_active.replace(false) {
            NSApplication::sharedApplication(self.mtm()).stopModalWithCode(NSModalResponseStop);
        }
    }

    fn try_dismiss(&self) -> bool {
        let should_close = {
            let mut slot = self.ivars().account.borrow_mut();
            let Some(account) = slot.as_mut() else {
                return true;
            };
            account.dismiss()
        };
        if should_close {
            self.stop_modal();
            true
        } else {
            self.render();
            false
        }
    }

    fn clear_targets(&self) {
        let ivars = self.ivars();
        // SAFETY: Passing `None` clears the weak target reference and action selector.
        unsafe {
            for button in &ivars.buttons {
                button.setTarget(None);
                button.setAction(None);
            }
            ivars.accounts.setTarget(None);
            ivars.accounts.setAction(None);
            ivars.close.setTarget(None);
            ivars.close.setAction(None);
        }
    }
}

struct CleanupGuard<'a> {
    owner: &'a NSWindow,
    coordinator: &'a Coordinator,
}

impl Drop for CleanupGuard<'_> {
    fn drop(&mut self) {
        self.coordinator.invalidate_timer();
        self.coordinator.stop_modal();
        let window = &self.coordinator.ivars().window;
        window.setDelegate(None);
        self.owner.removeChildWindow(window);
        window.orderOut(None);
        window.close();
        self.coordinator.clear_targets();
        // Drop `Dialog` synchronously so any operation started here is cancelled on close
        // rather than waiting for an outer autorelease pool drain.
        drop(self.coordinator.ivars().account.borrow_mut().take());
    }
}

fn is_first_responder(window: &NSWindow, responder: &NSResponder) -> bool {
    window.firstResponder().is_some_and(|current| {
        std::ptr::eq(Retained::as_ptr(&current), std::ptr::from_ref(responder))
    })
}

fn copy_code(code: &str) -> bool {
    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    let text = NSString::from_str(code);
    // SAFETY: `NSPasteboardTypeString` is a static AppKit pasteboard type constant.
    pasteboard.setString_forType(&text, unsafe { NSPasteboardTypeString })
}

pub(super) fn show_accounts(owner: &WebviewWindow, account: Dialog) -> Result<(), String> {
    let mtm =
        MainThreadMarker::new().ok_or("The native account window must open on the main thread.")?;
    let owner_ptr = owner
        .ns_window()
        .map_err(|_| "The owner window is unavailable.")?;
    if owner_ptr.is_null() {
        return Err("The owner window is unavailable.".into());
    }
    // SAFETY: Runs on Tauri's main thread where `owner` is a live `WebviewWindow` backed by an
    // AppKit `NSWindow`. Retaining keeps it alive for the full modal lifetime.
    let owner_window = unsafe {
        Retained::retain(owner_ptr.cast::<NSWindow>()).ok_or("The owner window is unavailable.")?
    };

    let coordinator = Coordinator::new(mtm, account);
    let _cleanup = CleanupGuard {
        owner: &owner_window,
        coordinator: &coordinator,
    };

    coordinator.render();
    coordinator.position_over_owner(&owner_window);
    let window = &coordinator.ivars().window;
    // SAFETY: Both `owner_window` and `window` are live main-thread `NSWindow` instances,
    // and `CleanupGuard` detaches the child window before returning.
    unsafe { owner_window.addChildWindow_ordered(window, NSWindowOrderingMode::Above) };
    window.makeFirstResponder(Some(&coordinator.ivars().close));
    window.makeKeyAndOrderFront(None);

    coordinator.start_timer();
    coordinator.ivars().modal_active.set(true);
    NSApplication::sharedApplication(mtm).runModalForWindow(window);
    Ok(())
}
