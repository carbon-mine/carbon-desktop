/* SPDX-License-Identifier: MPL-2.0 */
use accesskit::{
    Action, ActionData, ActionRequest, Live, Node, NodeId, Rect, Role, TextPosition, TextSelection,
    Toggled, TreeId, TreeInfo, TreeUpdate,
};
#[cfg(any(windows, target_os = "linux"))]
use accesskit::{ActionHandler, ActivationHandler};
use gpui::{
    AnyElement, App, Bounds, Context, Element, ElementId, Entity, EntityInputHandler, FocusHandle,
    Focusable, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, Point, Render,
    Window, px,
};
use gpui_component::input::InputState;
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    sync::{Arc, Mutex},
};

const ROOT: NodeId = NodeId(0);
type Snapshot = Arc<Mutex<Option<TreeUpdate>>>;
type Invoke = Rc<dyn Fn(ActionRequest, &mut Window, &mut App)>;

#[cfg(any(windows, target_os = "linux"))]
struct Activation(Snapshot);
#[cfg(any(windows, target_os = "linux"))]
impl ActivationHandler for Activation {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.0.lock().ok()?.clone()
    }
}

#[cfg(any(windows, target_os = "linux"))]
struct Actions(async_channel::Sender<ActionRequest>);
#[cfg(any(windows, target_os = "linux"))]
impl ActionHandler for Actions {
    fn do_action(&mut self, request: ActionRequest) {
        // Platform callbacks may run off the GPUI thread. Queue a bounded request and return.
        let _ = self.0.try_send(request);
    }
}

#[cfg(target_os = "linux")]
struct Deactivation;
#[cfg(target_os = "linux")]
impl accesskit::DeactivationHandler for Deactivation {
    fn deactivate_accessibility(&mut self) {}
}

#[cfg(any(windows, target_os = "linux"))]
enum Platform {
    #[cfg(windows)]
    Windows(accesskit_windows::SubclassingAdapter),
    #[cfg(target_os = "linux")]
    Linux(accesskit_unix::Adapter),
}

#[cfg(any(windows, target_os = "linux"))]
impl Platform {
    #[cfg(windows)]
    fn attach(window: &Window, activation: Activation, actions: Actions) -> Self {
        use accesskit_windows::{HWND, SubclassingAdapter};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle =
            HasWindowHandle::window_handle(window).expect("GPUI Win32 window has a native handle");
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            unreachable!("GPUI Windows window has a Win32 handle");
        };
        Self::Windows(SubclassingAdapter::new(
            HWND(handle.hwnd.get() as *mut _),
            activation,
            actions,
        ))
    }

    #[cfg(target_os = "linux")]
    fn attach(_: &Window, activation: Activation, actions: Actions) -> Self {
        Self::Linux(accesskit_unix::Adapter::new(
            activation,
            actions,
            Deactivation,
        ))
    }
}

#[derive(Default)]
struct Frame {
    nodes: Vec<(NodeId, Node)>,
    parents: Vec<NodeId>,
    children: HashMap<NodeId, Vec<NodeId>>,
    focus: Option<NodeId>,
    routes: HashMap<NodeId, Invoke>,
}

struct State {
    previous_focus: std::cell::Cell<Option<NodeId>>,
    focus_after_paint: RefCell<Option<ElementId>>,
    title: String,
    pinned_snapshot: Snapshot,
    #[cfg(any(windows, target_os = "linux"))]
    platform: RefCell<Platform>,
    frame: RefCell<Frame>,
    routes: RefCell<HashMap<NodeId, Invoke>>,
    home_switcher_trace: crate::home_switcher_trace::HomeSwitcherTrace,
}

/// One real adapter per GPUI top-level window. Render wrappers capture painted geometry,
/// focus and commands from those controls. The platform thread only sees immutable trees.
#[derive(Clone)]
pub struct Accessibility(Rc<State>);

impl Accessibility {
    /// Recheck visibility when a validation message changes the scroll viewport
    /// around a control that already has focus.
    pub fn reveal_focused_control(&self) {
        self.0.previous_focus.set(None);
    }

    /// Resolve a navigation destination against the newly mounted button.
    /// A handle from the old surface can point to a control that no longer exists.
    pub fn focus_button_after_paint(&self, id: impl Into<ElementId>) {
        self.0.focus_after_paint.replace(Some(id.into()));
    }

    pub fn new<T: Render>(window: &mut Window, cx: &mut Context<T>, title: String) -> Self {
        Self::with_home_switcher_trace(window, cx, title, Default::default())
    }

    pub(crate) fn with_home_switcher_trace<T: Render>(
        window: &mut Window,
        cx: &mut Context<T>,
        title: String,
        home_switcher_trace: crate::home_switcher_trace::HomeSwitcherTrace,
    ) -> Self {
        let snapshot = Snapshot::default();
        #[cfg(any(windows, target_os = "linux"))]
        let (send, receive) = async_channel::bounded(128);
        #[cfg(any(windows, target_os = "linux"))]
        let platform = Platform::attach(window, Activation(snapshot.clone()), Actions(send));
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = (window, cx);
        let state = Rc::new(State {
            previous_focus: Default::default(),
            focus_after_paint: RefCell::default(),
            title,
            pinned_snapshot: snapshot,
            #[cfg(any(windows, target_os = "linux"))]
            platform: RefCell::new(platform),
            frame: RefCell::new(Frame::default()),
            routes: RefCell::new(HashMap::new()),
            home_switcher_trace,
        });
        #[cfg(any(windows, target_os = "linux"))]
        let weak = Rc::downgrade(&state);
        #[cfg(any(windows, target_os = "linux"))]
        cx.spawn_in(window, async move |_, cx| {
            while let Ok(request) = receive.recv().await {
                #[cfg(target_os = "linux")]
                if request.target_tree != TreeId::ROOT
                    || !matches!(
                        request.action,
                        Action::Focus | Action::Click | Action::SetValue | Action::ScrollIntoView
                    )
                {
                    continue;
                }
                let Some(state) = weak.upgrade() else { break };
                if cx
                    .update(move |window, cx| {
                        let route = state.routes.borrow().get(&request.target_node).cloned();
                        if let Some(route) = route {
                            route(request, window, cx);
                            // X11 may remain idle after a bus-only action. Draw after the entity
                            // updates so AT can read the new focus and values immediately.
                            #[cfg(target_os = "linux")]
                            window.defer(cx, |window, cx| {
                                window.refresh();
                                window.draw(cx).clear();
                            });
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        #[cfg(target_os = "linux")]
        {
            let weak = Rc::downgrade(&state);
            cx.observe_window_activation(window, move |_, window, _| {
                if let Some(state) = weak.upgrade() {
                    let Platform::Linux(adapter) = &mut *state.platform.borrow_mut();
                    adapter.update_window_focus_state(window.is_window_active());
                }
            })
            .detach();
        }
        Self(state)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep visual identity, accessibility state, and activation on one control."
    )]
    pub fn button(
        &self,
        element: impl IntoElement,
        id: ElementId,
        label: impl Into<String>,
        role: Role,
        disabled: bool,
        selected: Option<bool>,
        action: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Semantic {
        let node = button_node(role, label.into(), disabled, selected);
        let kind = if disabled {
            Binding::None
        } else {
            Binding::Button(
                id.clone(),
                Rc::new(move |request, window, cx| {
                    if request.action == Action::Click {
                        action(window, cx);
                    }
                }),
            )
        };
        self.wrap(element, format!("{id:?}"), node, kind)
    }

    /// A folder heading that discloses its members. The element owns its focus
    /// handle and toggle key handling; this node reports the expanded state and
    /// accepts the same expand/collapse actions assistive technology invokes.
    pub fn disclosure(
        &self,
        element: impl IntoElement,
        id: ElementId,
        label: impl Into<String>,
        expanded: bool,
        focus: FocusHandle,
        action: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Semantic {
        let mut node = Node::new(Role::ListItem);
        node.set_label(label.into());
        node.set_expanded(expanded);
        node.add_action(Action::Focus);
        node.add_action(Action::Click);
        node.add_action(Action::Expand);
        node.add_action(Action::Collapse);
        self.wrap(
            element,
            format!("{id:?}"),
            node,
            Binding::TrackedControl(
                focus,
                Rc::new(move |request, window, cx| match request.action {
                    Action::Click => action(!expanded, window, cx),
                    Action::Expand => action(true, window, cx),
                    Action::Collapse => action(false, window, cx),
                    _ => {}
                }),
            ),
        )
    }

    pub fn input(
        &self,
        element: impl IntoElement,
        label: &'static str,
        role: Role,
        input: &Entity<InputState>,
        disabled: bool,
        cx: &App,
    ) -> Semantic {
        let mut node = Node::new(role);
        node.set_label(label);
        node.set_value(input.read(cx).value().to_string());
        let kind = if disabled {
            node.set_disabled();
            Binding::None
        } else {
            node.add_action(Action::Focus);
            node.add_action(Action::SetValue);
            let focus = input.read(cx).focus_handle(cx);
            let editable = input.downgrade();
            Binding::Input(
                input.clone(),
                focus,
                Rc::new(move |request, window, cx| {
                    if let (Action::SetValue, Some(ActionData::Value(value))) =
                        (request.action, request.data)
                        && value.len() <= 4096
                    {
                        let _ = editable.update(cx, |input, cx| {
                            input.set_value(value.into_string(), window, cx);
                        });
                    }
                }),
            )
        };
        self.wrap(element, label.into(), node, kind)
    }

    pub fn text(
        &self,
        element: impl IntoElement,
        id: impl Into<String>,
        text: impl Into<String>,
        role: Role,
    ) -> Semantic {
        let mut node = Node::new(role);
        if role == Role::Label {
            node.set_value(text.into());
        } else {
            node.set_label(text.into());
        }
        if matches!(role, Role::Status | Role::Alert) {
            node.set_live(if role == Role::Alert {
                Live::Assertive
            } else {
                Live::Polite
            });
        }
        self.wrap(element, id.into(), node, Binding::None)
    }

    /// A live alert whose text can be reached and scrolled from the keyboard.
    pub fn alert(
        &self,
        element: impl IntoElement,
        id: impl Into<String>,
        text: impl Into<String>,
        focus: &FocusHandle,
    ) -> Semantic {
        let mut node = Node::new(Role::Alert);
        node.set_label(text.into());
        node.set_live(Live::Assertive);
        node.add_action(Action::Focus);
        self.wrap(
            element,
            id.into(),
            node,
            Binding::Group(Some(focus.clone())),
        )
    }

    pub fn progress(&self, meter: &Entity<super::progress::Meter>, cx: &App) -> Semantic {
        let mut node = Node::new(Role::ProgressIndicator);
        let update = meter.read(cx).target;
        node.set_label(update.label());
        if let super::progress::Update::Transfer(sample) = update {
            node.set_value(sample.counts());
            if let Some(fraction) = sample.fraction() {
                node.set_min_numeric_value(0.);
                node.set_max_numeric_value(100.);
                node.set_numeric_value(fraction * 100.);
            }
        }
        self.wrap(meter.clone(), "task-progress".into(), node, Binding::None)
    }

    pub fn group(
        &self,
        element: impl IntoElement,
        id: impl Into<String>,
        label: impl Into<String>,
        role: Role,
    ) -> Semantic {
        let mut node = Node::new(role);
        node.set_label(label.into());
        self.wrap(element, id.into(), node, Binding::Group(None))
    }

    pub fn focus_group(
        &self,
        element: impl IntoElement,
        id: &'static str,
        label: &'static str,
        role: Role,
        focus: &FocusHandle,
    ) -> Semantic {
        let mut node = Node::new(role);
        node.set_label(label);
        node.add_action(Action::Focus);
        self.wrap(
            element,
            id.into(),
            node,
            Binding::Group(Some(focus.clone())),
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "A splitter reports its label, role, bounds, value, and focus together."
    )]
    pub fn splitter(
        &self,
        element: impl IntoElement,
        id: &'static str,
        label: &'static str,
        minimum: f32,
        maximum: f32,
        value: f32,
        focus: FocusHandle,
    ) -> Semantic {
        let mut node = Node::new(Role::Splitter);
        node.set_label(label);
        node.set_description(
            "Use arrow keys to resize. Home and End set the bounds. Enter resets.",
        );
        node.set_orientation(accesskit::Orientation::Vertical);
        node.set_min_numeric_value(f64::from(minimum));
        node.set_max_numeric_value(f64::from(maximum));
        node.set_numeric_value(f64::from(value));
        node.add_action(Action::Focus);
        self.wrap(element, id.into(), node, Binding::Group(Some(focus)))
    }

    pub fn frame(&self, element: impl IntoElement, blocked: bool) -> Semantic {
        self.frame_with_warm_timing(element, blocked, None)
    }

    pub(crate) fn frame_with_warm_timing(
        &self,
        element: impl IntoElement,
        blocked: bool,
        timing: Option<crate::home_switcher_trace::WarmTiming>,
    ) -> Semantic {
        let element = element.into_any_element();
        let element = if let Some(timing) = timing.as_ref() {
            timing.wrap_frame(element)
        } else {
            self.0.home_switcher_trace.wrap_ready_frame(element)
        };
        self.wrap(
            element,
            String::new(),
            Node::new(Role::Window),
            Binding::Frame(blocked, timing),
        )
    }

    fn wrap(
        &self,
        element: impl IntoElement,
        id: String,
        node: Node,
        binding: Binding,
    ) -> Semantic {
        Semantic {
            state: self.0.clone(),
            element: element.into_any_element(),
            id,
            node,
            binding,
            focus_outline: None,
            scroll_on_focus: None,
        }
    }
}

enum Binding {
    None,
    Group(Option<FocusHandle>),
    Frame(bool, Option<crate::home_switcher_trace::WarmTiming>),
    Button(ElementId, Invoke),
    TrackedControl(FocusHandle, Invoke),
    Input(Entity<InputState>, FocusHandle, Invoke),
}

pub struct Semantic {
    state: Rc<State>,
    element: AnyElement,
    id: String,
    node: Node,
    binding: Binding,
    focus_outline: Option<gpui::Hsla>,
    scroll_on_focus: Option<gpui::ScrollHandle>,
}

impl Semantic {
    /// Reveal a newly focused row; subsequent wheel scrolling remains under user control.
    /// The action also gives assistive technology a way to scroll an off-screen row
    /// into view (UI Automation ScrollItemPattern, AT-SPI ScrollTo).
    pub fn within_scroller(mut self, scroll: &gpui::ScrollHandle) -> Self {
        self.node = scrollable_node(self.node);
        self.scroll_on_focus = Some(scroll.clone());
        self
    }

    pub fn with_focus_outline(mut self, color: gpui::Hsla) -> Self {
        self.focus_outline = Some(color);
        self
    }

    pub fn with_focus(mut self, handle: FocusHandle) -> Self {
        if let Binding::Button(_, callback) = &self.binding {
            self.binding = Binding::TrackedControl(handle, callback.clone());
        }
        self
    }

    /// Guidance announced with the control; its name, role and state stay unchanged.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        let description = description.into();
        self.node = described(self.node, &description);
        self
    }
}

impl IntoElement for Semantic {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Semantic {
    type RequestLayoutState = Option<FocusHandle>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Option<FocusHandle>) {
        let layout = self.element.request_layout(window, cx);
        let focus = match &self.binding {
            Binding::Button(id, _) => {
                // GPUI Component pushes the Button type name before Button::render uses this key.
                let component =
                    ElementId::Name(std::any::type_name::<gpui_component::button::Button>().into());
                let handle = window.with_id(component, |window| {
                    window.use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle())
                });
                Some(handle.read(cx).clone())
            }
            Binding::Input(_, focus, _)
            | Binding::Group(Some(focus))
            | Binding::TrackedControl(focus, _) => Some(focus.clone()),
            _ => None,
        };
        (layout, focus)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Option<FocusHandle>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        focus: &mut Option<FocusHandle>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Binding::Frame(blocked, timing) = &self.binding {
            self.state.frame.replace(Frame::default());
            self.element.paint(window, cx);
            self.state
                .publish(bounds, *blocked, window, cx, timing.clone());
            return;
        }

        let node_id = {
            let mut frame = self.state.frame.borrow_mut();
            let parent = frame.parents.last().copied().unwrap_or(ROOT);
            let id = node_id(parent, &self.id);
            let mut node = self.node.clone();
            let clipped = bounds.intersect(&window.content_mask().bounds);
            if clipped.size.width > px(0.) && clipped.size.height > px(0.) {
                node.set_bounds(rect(clipped, scale(window)));
            }
            if let Some(focus) = focus {
                let focus_requested = matches!(&self.binding, Binding::Button(button_id, _)
                    if self.state.focus_after_paint.borrow().as_ref() == Some(button_id));
                if focus_requested {
                    self.state.focus_after_paint.take();
                    let target = focus.clone();
                    window.on_next_frame(move |window, _| target.focus(window));
                }
                if focus.is_focused(window) {
                    frame.focus = Some(id);
                    if self.state.previous_focus.get() != Some(id)
                        && let Some(scroll) = &self.scroll_on_focus
                    {
                        let dy = reveal_delta(bounds, scroll.bounds());
                        if dy != px(0.) {
                            let scroll = scroll.clone();
                            window.on_next_frame(move |window, _| {
                                let mut offset = scroll.offset();
                                offset.y += dy;
                                scroll.set_offset(offset);
                                window.refresh();
                            });
                        }
                    }
                }
            }
            if focus.is_some() || self.scroll_on_focus.is_some() {
                let callback = match &self.binding {
                    Binding::Button(_, callback)
                    | Binding::Input(_, _, callback)
                    | Binding::TrackedControl(_, callback) => Some(callback.clone()),
                    _ => None,
                };
                let focus = focus.clone();
                let scroll = self.scroll_on_focus.clone();
                // Requests may be queued before the next paint. Track how far the scroller has
                // moved since these bounds were painted so a repeat request is a no-op.
                let painted_offset = scroll.as_ref().map(|scroll| scroll.offset().y);
                frame.routes.insert(
                    id,
                    Rc::new(move |request, window, cx| {
                        if request.action == Action::Focus {
                            if let Some(focus) = &focus {
                                if !window.is_window_active() {
                                    window.activate_window();
                                }
                                focus.focus(window);
                            }
                        } else if request.action == Action::ScrollIntoView {
                            if let (Some(scroll), Some(painted)) = (&scroll, painted_offset) {
                                let offset = scroll.offset();
                                let target = Bounds::new(
                                    Point::new(
                                        bounds.origin.x,
                                        bounds.origin.y + offset.y - painted,
                                    ),
                                    bounds.size,
                                );
                                let dy = reveal_delta(target, scroll.bounds());
                                if dy != px(0.) {
                                    let mut offset = offset;
                                    offset.y += dy;
                                    scroll.set_offset(offset);
                                    window.refresh();
                                }
                            }
                        } else if let Some(callback) = &callback {
                            callback(request, window, cx);
                        }
                    }),
                );
            }
            if matches!(node.role(), Role::TextInput | Role::SearchInput) {
                // AT-SPI EditableText is available only when the field has a text run.
                let text = node.value().unwrap_or_default();
                let mut run = Node::new(Role::TextRun);
                run.set_value(text);
                run.set_character_lengths(
                    text.chars()
                        .map(|ch| ch.len_utf8() as u8)
                        .collect::<Vec<_>>(),
                );
                let run_id = node_id(id, "text");
                if let Binding::Input(input, _, _) = &self.binding {
                    let selection =
                        input.update(cx, |input, cx| input.selected_text_range(false, window, cx));
                    if let Some(selection) = selection {
                        let position = |offset| TextPosition {
                            node: run_id,
                            character_index: scalar_index(text, offset),
                        };
                        let (start, end) = (
                            position(selection.range.start),
                            position(selection.range.end),
                        );
                        let (anchor, focus) = if selection.reversed {
                            (end, start)
                        } else {
                            (start, end)
                        };
                        node.set_text_selection(TextSelection { anchor, focus });
                    }
                }
                frame.children.entry(id).or_default().push(run_id);
                frame.nodes.push((run_id, run));
            }
            frame.children.entry(parent).or_default().push(id);
            frame.nodes.push((id, node));
            if matches!(self.binding, Binding::Group(_)) {
                frame.parents.push(id);
            }
            id
        };

        self.element.paint(window, cx);
        if let Some(color) = self.focus_outline
            && focus
                .as_ref()
                .is_some_and(|handle| handle.is_focused(window))
        {
            let mut ring = gpui::outline(bounds.dilate(px(4.)), color, gpui::BorderStyle::Solid);
            ring.border_widths = px(2.).into();
            window.paint_quad(ring);
        }
        if matches!(self.binding, Binding::Group(_)) {
            let parent = self.state.frame.borrow_mut().parents.pop();
            debug_assert_eq!(parent, Some(node_id));
        }
    }
}

impl State {
    fn publish(
        self: &Rc<Self>,
        bounds: Bounds<Pixels>,
        blocked: bool,
        window: &mut Window,
        _cx: &mut App,
        timing: Option<crate::home_switcher_trace::WarmTiming>,
    ) {
        if let Some(timing) = &timing {
            timing.mark("tree_start");
        }
        let ready_tree = self.home_switcher_trace.is_first_ready_tree();
        if ready_tree {
            self.home_switcher_trace.mark("ready_tree_start");
        }
        let frame = self.frame.take();
        self.previous_focus.set(frame.focus);
        self.focus_after_paint.take();
        let (update, routes) = build_tree(frame, blocked, &self.title, rect(bounds, scale(window)));
        self.routes.replace(routes);

        let unchanged = self
            .pinned_snapshot
            .lock()
            .is_ok_and(|seen| seen.as_ref() == Some(&update));
        if !unchanged && let Ok(mut snapshot) = self.pinned_snapshot.lock() {
            snapshot.replace(update.clone());
        }
        let nodes = update.nodes.len();
        if ready_tree {
            self.home_switcher_trace.ready_tree_prepared(nodes);
        }
        if let Some(timing) = &timing {
            timing.mark("tree_end");
        }
        #[cfg(any(windows, target_os = "linux"))]
        let state = self.clone();
        #[cfg(any(windows, target_os = "linux"))]
        window.defer(_cx, move |_window, _| {
            #[cfg(windows)]
            {
                if let Some(timing) = &timing {
                    timing.mark("adapter_start");
                }
                let mut applied = false;
                if !unchanged {
                    let events = {
                        let Platform::Windows(adapter) = &mut *state.platform.borrow_mut();
                        if timing.is_some() {
                            adapter.update_if_active(|| {
                                applied = true;
                                update
                            })
                        } else {
                            adapter.update_if_active(|| update)
                        }
                    };
                    // UIA may synchronously make a new WM_GETOBJECT request.
                    if let Some(events) = events {
                        events.raise();
                    }
                }
                if let Some(timing) = &timing {
                    timing.mark("adapter_end");
                    timing.finish(nodes, applied);
                }
            }
            #[cfg(target_os = "linux")]
            {
                let Platform::Linux(adapter) = &mut *state.platform.borrow_mut();
                // GPUI coordinates are logical pixels. Wayland cannot report a global
                // origin. X11 bounds come from GPUI's current platform window.
                let outer = rect(_window.bounds(), 1.);
                let inner = Rect::new(
                    outer.x0,
                    outer.y0,
                    outer.x0 + f64::from(bounds.size.width),
                    outer.y0 + f64::from(bounds.size.height),
                );
                adapter.set_root_window_bounds(outer, inner);
                adapter.update_window_focus_state(_window.is_window_active());
                if !unchanged {
                    adapter.update_if_active(|| update);
                }
            }
        });
    }
}

/// A button exposes activation only while the visual control accepts it.
fn button_node(role: Role, label: String, disabled: bool, selected: Option<bool>) -> Node {
    let mut node = Node::new(role);
    node.set_label(label);
    if let Some(selected) = selected {
        node.set_selected(selected);
        if matches!(role, Role::RadioButton | Role::CheckBox) {
            node.set_toggled(Toggled::from(selected));
        }
    }
    if disabled {
        node.set_disabled();
    } else {
        node.add_action(Action::Focus);
        node.add_action(Action::Click);
    }
    node
}

/// Attach guidance without changing what the control is or which option it names.
fn described(mut node: Node, description: &str) -> Node {
    node.set_description(description);
    node
}

/// A row inside a scroller answers ScrollIntoView as well as focus and activation.
fn scrollable_node(mut node: Node) -> Node {
    node.add_action(Action::ScrollIntoView);
    node
}

/// Compose the painted frame into the immutable tree the platform thread reads.
/// A blocked frame belongs to an open dialog: its nodes stay readable, but every
/// control the dialog owns loses its actions and route, and focus reports the root.
fn build_tree(
    mut frame: Frame,
    blocked: bool,
    title: &str,
    bounds: Rect,
) -> (TreeUpdate, HashMap<NodeId, Invoke>) {
    for (id, node) in &mut frame.nodes {
        if let Some(children) = frame.children.remove(id) {
            node.set_children(children);
        }
        if blocked && frame.routes.contains_key(id) {
            node.set_disabled();
            node.remove_action(Action::Focus);
            node.remove_action(Action::Click);
            node.remove_action(Action::SetValue);
            node.remove_action(Action::ScrollIntoView);
        }
    }
    let mut root = Node::new(Role::Window);
    root.set_label(title.to_owned());
    root.set_bounds(bounds);
    root.set_children(frame.children.remove(&ROOT).unwrap_or_default());
    frame.nodes.push((ROOT, root));
    let mut tree = TreeInfo::new(ROOT);
    tree.toolkit_name = Some("GPUI".into());
    let update = TreeUpdate {
        nodes: frame.nodes,
        tree: Some(tree),
        tree_id: TreeId::ROOT,
        focus: if blocked {
            ROOT
        } else {
            frame.focus.unwrap_or(ROOT)
        },
    };
    let routes = if blocked {
        HashMap::new()
    } else {
        frame.routes
    };
    (update, routes)
}

fn node_id(parent: NodeId, id: &str) -> NodeId {
    let mut hash = DefaultHasher::new();
    parent.hash(&mut hash);
    id.hash(&mut hash);
    NodeId(hash.finish().max(1))
}

fn scalar_index(text: &str, utf16_offset: usize) -> usize {
    let mut units = 0;
    text.chars()
        .take_while(|ch| {
            units += ch.len_utf16();
            units <= utf16_offset
        })
        .count()
}

/// Minimal vertical scroll that brings a row fully inside the scroller viewport.
fn reveal_delta(target: Bounds<Pixels>, viewport: Bounds<Pixels>) -> Pixels {
    // A row taller than the viewport cannot fit. Align its top so a repeated
    // request is a no-op instead of alternating between the two edges.
    if target.size.height >= viewport.size.height {
        return viewport.top() - target.top();
    }
    if target.top() < viewport.top() {
        viewport.top() - target.top()
    } else if target.bottom() > viewport.bottom() {
        viewport.bottom() - target.bottom()
    } else {
        px(0.)
    }
}

fn scale(window: &Window) -> f64 {
    if cfg!(windows) {
        f64::from(window.scale_factor())
    } else {
        1.
    }
}

fn rect(bounds: Bounds<Pixels>, scale: f64) -> Rect {
    let end = bounds.bottom_right();
    Rect::new(
        f64::from(bounds.origin.x) * scale,
        f64::from(bounds.origin.y) * scale,
        f64::from(end.x) * scale,
        f64::from(end.y) * scale,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Point, Size};

    fn band(top: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(Point::new(px(0.), px(top)), Size::new(px(200.), px(height)))
    }

    const ROW: NodeId = NodeId(11);
    const LABEL: NodeId = NodeId(12);

    fn window_rect() -> Rect {
        Rect::new(0., 0., 800., 600.)
    }

    fn published(update: &TreeUpdate, id: NodeId) -> &Node {
        &update
            .nodes
            .iter()
            .find(|(candidate, _)| *candidate == id)
            .expect("node is published")
            .1
    }

    /// One painted pass: a scrollable, editable row and a read-only label under the root.
    fn painted_frame(focus: Option<NodeId>) -> Frame {
        let mut row = scrollable_node(button_node(Role::Button, "Play".into(), false, None));
        row.add_action(Action::SetValue);
        let mut label = Node::new(Role::Label);
        label.set_value("1.20.1");
        Frame {
            nodes: vec![(ROW, row), (LABEL, label)],
            parents: Vec::new(),
            children: HashMap::from([(ROOT, vec![ROW, LABEL])]),
            focus,
            routes: HashMap::from([(
                ROW,
                Rc::new(|_: ActionRequest, _: &mut Window, _: &mut App| {}) as Invoke,
            )]),
        }
    }

    #[test]
    fn an_unblocked_frame_reports_the_focused_row_and_keeps_its_route() {
        let (update, routes) = build_tree(painted_frame(Some(ROW)), false, "Carbon", window_rect());

        assert_eq!(update.focus, ROW);
        assert!(routes.contains_key(&ROW));
        assert_eq!(update.tree_id, TreeId::ROOT);
        assert_eq!(
            update.nodes.iter().filter(|(id, _)| *id == ROOT).count(),
            1,
            "a frame publishes exactly one window root"
        );
        let row = published(&update, ROW);
        assert!(!row.is_disabled());
        assert!(row.supports_action(Action::Focus));
        assert!(row.supports_action(Action::Click));
        assert!(row.supports_action(Action::ScrollIntoView));
        let root = published(&update, ROOT);
        assert_eq!(root.role(), Role::Window);
        assert_eq!(root.label(), Some("Carbon"));
        assert_eq!(root.children(), [ROW, LABEL].as_slice());
    }

    #[test]
    fn a_blocked_frame_filters_actions_and_moves_focus_to_the_root() {
        let (update, routes) = build_tree(painted_frame(Some(ROW)), true, "Carbon", window_rect());

        assert!(
            routes.is_empty(),
            "a blocked frame leaves no route to invoke"
        );
        assert_eq!(update.focus, ROOT);
        let row = published(&update, ROW);
        assert!(row.is_disabled());
        for action in [
            Action::Focus,
            Action::Click,
            Action::SetValue,
            Action::ScrollIntoView,
        ] {
            assert!(
                !row.supports_action(action),
                "blocked row still exposes {action:?}"
            );
        }
        // The owning dialog's own content stays readable.
        let label = published(&update, LABEL);
        assert_eq!(label.value(), Some("1.20.1"));
        assert!(!label.is_disabled());
        assert_eq!(published(&update, ROOT).children(), [ROW, LABEL].as_slice());
    }

    #[test]
    fn a_blocked_frame_suppresses_only_nodes_it_routed() {
        let mut frame = painted_frame(Some(ROW));
        frame.routes.clear();
        let (update, routes) = build_tree(frame, true, "Carbon", window_rect());

        assert!(routes.is_empty());
        assert_eq!(update.focus, ROOT);
        let row = published(&update, ROW);
        assert!(!row.is_disabled());
        assert!(row.supports_action(Action::Focus));
    }

    #[test]
    fn an_empty_frame_has_only_the_root_and_root_focus() {
        let (update, routes) = build_tree(Frame::default(), false, "Carbon", window_rect());

        assert_eq!(update.focus, ROOT);
        assert!(routes.is_empty());
        assert_eq!(update.nodes.len(), 1);
        assert!(published(&update, ROOT).children().is_empty());
    }

    #[test]
    fn a_scrolled_row_accepts_scroll_into_view() {
        let plain = button_node(Role::Button, "Play".into(), false, None);
        assert!(!plain.supports_action(Action::ScrollIntoView));

        let row = scrollable_node(plain);
        assert!(row.supports_action(Action::ScrollIntoView));
        // Scrolling is additive: focus and activation survive.
        assert!(row.supports_action(Action::Focus));
        assert!(row.supports_action(Action::Click));
    }

    #[test]
    fn a_disabled_button_exposes_neither_focus_nor_activation() {
        let node = button_node(Role::Button, "Save".into(), true, None);

        assert!(node.is_disabled());
        assert_eq!(node.label(), Some("Save"));
        assert!(!node.supports_action(Action::Focus));
        assert!(!node.supports_action(Action::Click));
    }

    #[test]
    fn guidance_describes_a_radio_without_replacing_its_name_or_selection() {
        let radio = button_node(Role::RadioButton, "Worlds".into(), false, Some(true));
        assert_eq!(radio.description(), None);

        let radio = described(
            radio,
            "Foreground named local worlds and recommend one on Home.",
        );
        assert_eq!(radio.label(), Some("Worlds"));
        assert_eq!(radio.toggled(), Some(Toggled::True));
        assert_eq!(
            radio.description(),
            Some("Foreground named local worlds and recommend one on Home.")
        );
    }

    #[test]
    fn a_selected_row_reports_selection_while_a_checkbox_toggles() {
        let row = button_node(Role::ListItem, "Instance 099".into(), false, Some(true));
        assert_eq!(row.is_selected(), Some(true));
        assert_eq!(row.toggled(), None, "a list row is selected, not toggled");

        let checkbox = button_node(Role::CheckBox, "Remember me".into(), false, Some(false));
        assert_eq!(checkbox.toggled(), Some(Toggled::False));
    }

    #[test]
    fn a_row_inside_the_viewport_does_not_scroll() {
        assert_eq!(reveal_delta(band(40., 20.), band(0., 200.)), px(0.));
    }

    #[test]
    fn a_row_above_the_viewport_scrolls_down_to_its_top() {
        assert_eq!(reveal_delta(band(10., 20.), band(100., 200.)), px(90.));
        assert_eq!(reveal_delta(band(-20., 40.), band(0., 200.)), px(20.));
    }

    #[test]
    fn a_row_below_the_viewport_scrolls_up_to_its_bottom() {
        assert_eq!(reveal_delta(band(240., 20.), band(0., 200.)), px(-60.));
        assert_eq!(reveal_delta(band(190., 40.), band(0., 200.)), px(-30.));
    }

    #[test]
    fn a_tall_row_aligns_its_top_when_it_cannot_fit() {
        assert_eq!(reveal_delta(band(-10., 400.), band(0., 200.)), px(10.));
        assert_eq!(reveal_delta(band(500., 400.), band(0., 200.)), px(-500.));
        // A row already covering the viewport is already as visible as it can be.
        assert_eq!(reveal_delta(band(0., 400.), band(0., 200.)), px(0.));
    }
}
