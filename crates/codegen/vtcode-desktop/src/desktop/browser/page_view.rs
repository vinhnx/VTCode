//! The WebKit view: scaled layout, and telling the user's input from the
//! agent's.

use std::cell::{Cell, RefCell};

use futures::channel::mpsc::UnboundedSender;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, Message as _, define_class, msg_send, sel};
use objc2_app_kit::NSEvent;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_web_kit::{WKWebView, WKWebViewConfiguration};

use super::delegate::PageEvent;

pub(super) struct PageViewState {
    events: UnboundedSender<PageEvent>,
    /// Report the user's input. Off unless the agent has control.
    watched: Cell<bool>,
    /// The user gave input while watched.
    user_acted: Cell<bool>,
    /// The input being delivered is the agent's.
    agent_acts: Cell<bool>,
    /// The last mouse button went down for the agent.
    agent_pressed: Cell<bool>,
    /// Who the page asked to drag for, when the drag was refused.
    refused_drag: RefCell<Option<Retained<AnyObject>>>,
    /// Size to lay the page out for, when that is not the room it gets.
    layout: Cell<Option<NSSize>>,
    /// The frame GPUI gave the view last.
    room: Cell<NSRect>,
}

define_class!(
    // SAFETY: WKWebView may be subclassed. Every override ends in the same
    // method of the superclass, except a refused drag, which returns null as
    // AppKit does on failure. There is no `Drop`.
    #[unsafe(super(WKWebView))]
    #[thread_kind = MainThreadOnly]
    #[name = "VTCodeBrowserPageView"]
    #[ivars = PageViewState]
    pub(super) struct PageView;

    #[expect(unsafe_code, reason = "calls to super are Objective-C")]
    impl PageView {
        /// GPUI places the view with this. Its parent is a clipping view that
        /// holds nothing else.
        #[unsafe(method(setFrame:))]
        fn set_frame(&self, room: NSRect) {
            self.ivars().room.set(room);
            self.lay_out();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.ivars().agent_pressed.set(self.ivars().agent_acts.get());
            self.note_input();
            // SAFETY: the superclass handles this event.
            unsafe { msg_send![super(self), mouseDown: event] }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            self.note_input();
            // SAFETY: the superclass handles this event.
            unsafe { msg_send![super(self), rightMouseDown: event] }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            self.note_input();
            // SAFETY: the superclass handles this event.
            unsafe { msg_send![super(self), scrollWheel: event] }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            self.note_input();
            // SAFETY: the superclass handles this event.
            unsafe { msg_send![super(self), keyDown: event] }
        }

        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, event: &NSEvent) {
            self.note_input();
            // SAFETY: the superclass handles this event.
            unsafe { msg_send![super(self), otherMouseDown: event] }
        }

        /// Shortcuts such as paste. AppKit offers them to every view, so only
        /// those meant for the page count.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            if self.has_keyboard() {
                self.note_input();
            }
            // SAFETY: the superclass handles this event.
            unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, dragging: &AnyObject) -> bool {
            self.note_input();
            // SAFETY: the superclass takes the same argument.
            unsafe { msg_send![super(self), performDragOperation: dragging] }
        }

        /// A drag that leaves the page follows the user's pointer and drops
        /// where that is, also in another app. The agent never starts one.
        #[unsafe(method(beginDraggingSessionWithItems:event:source:))]
        fn begin_dragging(&self, items: &AnyObject, event: &AnyObject, source: &AnyObject) -> *mut AnyObject {
            if self.ivars().agent_pressed.get() {
                let _earlier = self.ivars().refused_drag.replace(Some(source.retain()));
                return std::ptr::null_mut();
            }
            // SAFETY: the superclass takes the same arguments.
            unsafe { msg_send![super(self), beginDraggingSessionWithItems: items, event: event, source: source] }
        }
    }
);

impl PageView {
    #[expect(unsafe_code, reason = "Objective-C initialiser")]
    pub(super) fn new(
        configuration: &WKWebViewConfiguration,
        events: UnboundedSender<PageEvent>,
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        let this: Allocated<Self> = Self::alloc(mtm);
        let this = this.set_ivars(PageViewState {
            events,
            watched: Cell::new(false),
            user_acted: Cell::new(false),
            agent_acts: Cell::new(false),
            agent_pressed: Cell::new(false),
            refused_drag: RefCell::new(None),
            layout: Cell::new(None),
            room: Cell::new(NSRect::ZERO),
        });
        // SAFETY: the designated initialiser of WKWebView.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO, configuration: configuration] }
    }

    pub(super) fn set_watched(&self, watched: bool) {
        self.ivars().watched.set(watched);
        if !watched {
            self.ivars().user_acted.set(false);
        }
    }

    pub(super) fn user_acted(&self) -> bool {
        self.ivars().user_acted.get()
    }

    /// Run `act`, and take the input it delivers for the agent's.
    pub(super) fn while_agent_acts(&self, act: impl FnOnce(&Self)) {
        self.ivars().agent_acts.set(true);
        act(self);
        self.ivars().agent_acts.set(false);
    }

    /// Tell the page that a refused drag is over, or it waits for it.
    #[expect(unsafe_code, reason = "NSDraggingSource is an Objective-C protocol")]
    pub(super) fn end_refused_drag(&self) {
        let Some(source) = self.ivars().refused_drag.take() else {
            return;
        };
        let ended = sel!(draggingSession:endedAtPoint:operation:);
        // SAFETY: the method of NSDraggingSource, called only when the source
        // has it. No session and no operation stand for a cancelled drag.
        unsafe {
            let answers: bool = msg_send![&*source, respondsToSelector: ended];
            if answers {
                let _: () = msg_send![
                    &*source,
                    draggingSession: std::ptr::null_mut::<AnyObject>(),
                    endedAtPoint: NSPoint::ZERO,
                    operation: 0_usize,
                ];
            }
        }
    }

    pub(super) fn set_layout(&self, size: Option<NSSize>) {
        if self.ivars().layout.replace(size) != size {
            self.lay_out();
        }
    }

    /// Fill the room, scaled when the page keeps a size of its own. Scaling the
    /// parent keeps the page's own coordinates, so layout, pictures, and input
    /// are the same at every size.
    #[expect(unsafe_code, reason = "calls to super are Objective-C")]
    fn lay_out(&self) {
        let room = self.ivars().room.get();
        let scale = match self.ivars().layout.get() {
            Some(size) if room.size.width > 0. && size.width > 0. => room.size.width / size.width,
            _ => 1.,
        };
        // SAFETY: plain calls on live views, on the main thread.
        if let Some(parent) = unsafe { self.superview() } {
            let clip = parent.frame().size;
            parent.setBoundsSize(NSSize::new(clip.width / scale, clip.height / scale));
        }
        let frame = NSRect::new(
            NSPoint::new(room.origin.x / scale, room.origin.y / scale),
            NSSize::new(room.size.width / scale, room.size.height / scale),
        );
        // SAFETY: the superclass handles its own frame.
        unsafe { msg_send![super(self), setFrame: frame] }
    }

    fn has_keyboard(&self) -> bool {
        let me: *const Self = self;
        self.window()
            .and_then(|window| window.firstResponder())
            .is_some_and(|holder| std::ptr::eq(Retained::as_ptr(&holder).cast(), me))
    }

    fn note_input(&self) {
        let state = self.ivars();
        if state.watched.get() && !state.agent_acts.get() {
            state.user_acted.set(true);
            let _delivered = state.events.unbounded_send(PageEvent::UserInput);
        }
    }
}
