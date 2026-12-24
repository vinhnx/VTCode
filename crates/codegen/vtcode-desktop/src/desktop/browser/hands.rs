//! The agent's eyes and hands: looks at the page and gives it input.
//!
//! Input goes straight to the page's view as events of its own. The Mac's
//! pointer stays where it is, and the keyboard stays with whatever the user is
//! typing in. Two things could still escape the page, and [`InputGuards`] stops
//! both: WebKit sends a key that the page ignored on to the app, and a click
//! can open a system menu that waits for the user.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::{Duration, Instant};

use block2::RcBlock;
use futures::channel::oneshot;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{ClassType as _, MainThreadMarker, Message as _, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType,
    NSImage, NSMenu, NSMenuDidBeginTrackingNotification, NSScreen,
};
use objc2_core_graphics::{CGEvent, CGScrollEventUnit};
use objc2_foundation::{
    NSDictionary, NSError, NSNotification, NSNotificationCenter, NSNumber, NSPoint, NSProcessInfo, NSRect, NSSize,
    NSString,
};
use objc2_web_kit::{WKContentWorld, WKSnapshotConfiguration};

use super::keys::{ESCAPE, Held, Stroke};
use super::page::BrowserPage;

const FIELD_SCRIPT: &str = include_str!("field.js");
const WORLD: &str = "vtcode-agent";
/// How long after the page handled agent input a menu still counts as its doing.
const MENU_WINDOW: Duration = Duration::from_secs(1);
/// Sent keys that could still come back.
const REMEMBERED_KEYS: usize = 64;

/// A position in the page, in points from its top left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::desktop) struct PagePoint {
    pub(in crate::desktop) x: f64,
    pub(in crate::desktop) y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::desktop) struct PageRect {
    pub(in crate::desktop) x: f64,
    pub(in crate::desktop) y: f64,
    pub(in crate::desktop) width: f64,
    pub(in crate::desktop) height: f64,
}

/// What typing would go into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum FocusedField {
    Text,
    /// A menu, a button, or nothing that takes text.
    Other,
    /// Holds a secret, or cannot be checked.
    Secret,
}

impl FocusedField {
    /// Anything unexpected counts as a secret.
    fn from_script(answer: Option<&str>) -> Self {
        match answer {
            Some("text") => Self::Text,
            Some("other" | "none") => Self::Other,
            _ => Self::Secret,
        }
    }
}

/// A picture of the page and its size in pixels.
pub(in crate::desktop) struct Picture {
    pub(in crate::desktop) png: Vec<u8>,
    pub(in crate::desktop) width: u32,
    pub(in crate::desktop) height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum PointerButton {
    Left,
    Right,
}

#[expect(unsafe_code, reason = "AppKit events and WebKit are Objective-C APIs")]
impl BrowserPage {
    /// Size the page is laid out for, in points.
    pub(in crate::desktop) fn size(&self) -> (f64, f64) {
        let size = self.web.bounds().size;
        (size.width, size.height)
    }

    /// Report the user's own input from now on, and keep the page running while
    /// other windows cover it.
    pub(in crate::desktop) fn set_controlled(&self, controlled: bool) {
        self.web.set_watched(controlled);
        if !controlled {
            self.guards.menus.stop_waiting();
        }
        let selector = sel!(_setWindowOcclusionDetectionEnabled:);
        // SAFETY: a private setter that takes one BOOL, called only when this
        // macOS has it.
        unsafe {
            if self.web.respondsToSelector(selector) {
                let _: () = msg_send![&*self.web, _setWindowOcclusionDetectionEnabled: !controlled];
            }
        }
    }

    /// A picture of `region`, or of all that is visible, exactly `width` pixels
    /// wide.
    pub(in crate::desktop) fn picture(
        &self,
        region: Option<PageRect>,
        width: u32,
        mtm: MainThreadMarker,
    ) -> oneshot::Receiver<Option<Picture>> {
        // SAFETY: plain setters on a new object, on the main thread.
        let configuration = unsafe {
            let configuration = WKSnapshotConfiguration::new(mtm);
            if let Some(PageRect { x, y, width, height }) = region {
                configuration.setRect(NSRect::new(NSPoint::new(x, y), NSSize::new(width, height)));
            }
            // WebKit takes points and answers in the pixels of the screen.
            let scale = self.web.window().map_or(1., |window| window.backingScaleFactor());
            configuration.setSnapshotWidth(Some(&NSNumber::new_f64(f64::from(width) / scale)));
            configuration
        };
        self.snapshot_with(&configuration)
    }

    pub(super) fn snapshot_with(&self, configuration: &WKSnapshotConfiguration) -> oneshot::Receiver<Option<Picture>> {
        let (done, taken) = oneshot::channel();
        let done = Cell::new(Some(done));
        let completion = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
            if let Some(done) = done.take() {
                // SAFETY: WebKit passes a live image, or null on failure.
                let picture = unsafe { image.as_ref() }.and_then(picture);
                let _delivered = done.send(picture);
            }
        });
        // SAFETY: plain calls on live objects; WebKit copies the block.
        unsafe {
            self.web
                .takeSnapshotWithConfiguration_completionHandler(Some(configuration), &completion);
        }
        taken
    }

    /// Ask what has the page's focus.
    ///
    /// WebKit holds an event back until the page has handled the one before,
    /// but lets questions pass. So wait for this answer after every event:
    /// then nothing is held back, and the answer is never about the page as it
    /// was before the last event.
    pub(in crate::desktop) fn focused_field(&self, mtm: MainThreadMarker) -> oneshot::Receiver<FocusedField> {
        let (done, answered) = oneshot::channel();
        let done = Cell::new(Some(done));
        let handled = self.guards.menus.asked();
        let completion = RcBlock::new(move |answer: *mut AnyObject, _error: *mut NSError| {
            handled();
            if let Some(done) = done.take() {
                // SAFETY: WebKit passes a live object, or null on failure.
                let answer = unsafe { answer.as_ref() }.and_then(|answer| answer.downcast_ref::<NSString>());
                let answer = answer.map(|answer| answer.to_string());
                let _delivered = done.send(FocusedField::from_script(answer.as_deref()));
            }
        });
        // SAFETY: plain calls on live objects; WebKit copies the block, and the
        // script takes no arguments.
        unsafe {
            self.web.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                &NSString::from_str(FIELD_SCRIPT),
                None,
                None,
                &agent_world(mtm),
                Some(&completion),
            );
        }
        answered
    }

    pub(in crate::desktop) fn press(&self, at: PagePoint, button: PointerButton, click: isize, held: Held) {
        let (kind, handler) = match button {
            PointerButton::Left => (NSEventType::LeftMouseDown, sel!(mouseDown:)),
            PointerButton::Right => (NSEventType::RightMouseDown, sel!(rightMouseDown:)),
        };
        self.pointer(kind, handler, at, click, held);
    }

    pub(in crate::desktop) fn release(&self, at: PagePoint, button: PointerButton, click: isize, held: Held) {
        let (kind, handler) = match button {
            PointerButton::Left => (NSEventType::LeftMouseUp, sel!(mouseUp:)),
            PointerButton::Right => (NSEventType::RightMouseUp, sel!(rightMouseUp:)),
        };
        self.pointer(kind, handler, at, click, held);
        self.web.end_refused_drag();
    }

    /// Let a button go outside the page. No element gets both halves, so this
    /// clicks nothing and drops nothing.
    pub(in crate::desktop) fn abandon_press(&self, button: PointerButton) {
        self.release(PagePoint { x: -1., y: -1. }, button, 1, Held::default());
    }

    /// Move the pointer. The page sees a drag when a button is down and a hover
    /// otherwise; it ignores plain move events in a window that is not active.
    pub(in crate::desktop) fn move_pointer(&self, at: PagePoint, held: Held) {
        self.pointer(NSEventType::LeftMouseDragged, sel!(mouseDragged:), at, 0, held);
    }

    fn pointer(&self, kind: NSEventType, handler: objc2::runtime::Sel, at: PagePoint, click: isize, held: Held) {
        let Some(window) = self.web.window() else {
            return;
        };
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            self.window_point(at),
            flags(held),
            NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(),
            None,
            0,
            click,
            1.,
        );
        if let Some(event) = event {
            self.deliver(handler, &event);
        }
    }

    /// Scroll by pixels. Positive values move the page's content up and left.
    pub(in crate::desktop) fn scroll(&self, at: PagePoint, x: i32, y: i32) {
        let event = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 2, -y, -x, 0);
        let (Some(event), Some(mtm)) = (event, MainThreadMarker::new()) else {
            return;
        };
        // Without a window of its own, the event takes a window position with
        // the vertical axis of the first screen.
        let screen = NSScreen::screens(mtm)
            .firstObject()
            .map_or(0., |screen| screen.frame().size.height);
        let place = self.window_point(at);
        CGEvent::set_location(Some(&event), NSPoint::new(place.x, screen - place.y));
        if let Some(event) = NSEvent::eventWithCGEvent(&event) {
            self.deliver(sel!(scrollWheel:), &event);
        }
    }

    pub(in crate::desktop) fn key_down(&self, stroke: &Stroke) {
        self.key(NSEventType::KeyDown, sel!(keyDown:), stroke);
    }

    pub(in crate::desktop) fn key_up(&self, stroke: &Stroke) {
        self.key(NSEventType::KeyUp, sel!(keyUp:), stroke);
    }

    fn key(&self, kind: NSEventType, handler: objc2::runtime::Sel, stroke: &Stroke) {
        let Some(window) = self.web.window() else {
            return;
        };
        let characters = NSString::from_str(&stroke.characters);
        let mut held = flags(stroke.held);
        if stroke.characters.starts_with(|key| ('\u{f700}'..='\u{f7ff}').contains(&key)) {
            held |= NSEventModifierFlags::Function;
        }
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind,
            NSPoint::ZERO,
            held,
            NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(),
            None,
            &characters,
            &characters,
            false,
            stroke.code,
        );
        if let Some(event) = event {
            self.guards.remember(&event);
            self.deliver(handler, &event);
        }
    }

    /// Put `text` into the focused field as one edit.
    pub(in crate::desktop) fn insert(&self, text: &str) {
        let anywhere = objc2_foundation::NSRange::new(objc2_foundation::NSNotFound.cast_unsigned(), 0);
        // SAFETY: the method of NSTextInputClient, which WKWebView implements.
        // A range at `NSNotFound` stands for the selection.
        unsafe {
            let _: () = msg_send![&*self.web, insertText: &*NSString::from_str(text), replacementRange: anywhere];
        }
    }

    pub(in crate::desktop) fn select_all(&self) {
        // SAFETY: an editing action that WKWebView implements.
        unsafe {
            let _: () = msg_send![&*self.web, selectAll: Option::<&AnyObject>::None];
        }
    }

    fn deliver(&self, handler: objc2::runtime::Sel, event: &NSEvent) {
        self.guards.menus.expect();
        self.web.while_agent_acts(|web| {
            // SAFETY: `handler` is an NSResponder method that takes one event
            // and returns nothing.
            unsafe {
                let _: () = objc2::runtime::MessageReceiver::send_message(web, handler, (event,));
            }
        });
    }

    fn window_point(&self, at: PagePoint) -> NSPoint {
        let y = if self.web.isFlipped() {
            at.y
        } else {
            self.web.bounds().size.height - at.y
        };
        self.web.convertPoint_toView(NSPoint::new(at.x, y), None)
    }
}

/// The content world of the field check. It sees into closed shadow trees
/// where this macOS can allow that; the check notices when it cannot.
#[expect(unsafe_code, reason = "a private WebKit setting is an Objective-C API")]
fn agent_world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
    let name = NSString::from_str(WORLD);
    let make = sel!(_worldWithConfiguration:);
    // SAFETY: private API, used only when the class and both methods exist. The
    // setter takes one BOOL, `setName:` a string, and the constructor returns a
    // world or null.
    let open = unsafe {
        AnyClass::get(c"_WKContentWorldConfiguration")
            .filter(|class| class.instance_method(sel!(setAllowAccessToClosedShadowRoots:)).is_some())
            .filter(|_| WKContentWorld::class().class_method(make).is_some())
            .and_then(|class| {
                let settings: Option<Retained<AnyObject>> = msg_send![class, new];
                let settings = settings?;
                let _: () = msg_send![&*settings, setName: &*name];
                let _: () = msg_send![&*settings, setAllowAccessToClosedShadowRoots: true];
                let world: Option<Retained<WKContentWorld>> =
                    msg_send![WKContentWorld::class(), _worldWithConfiguration: &*settings];
                world
            })
    };
    // SAFETY: a plain constructor on the main thread.
    open.unwrap_or_else(|| unsafe { WKContentWorld::worldWithName(&name, mtm) })
}

fn flags(held: Held) -> NSEventModifierFlags {
    let mut flags = NSEventModifierFlags::empty();
    for (is_held, flag) in [
        (held.shift, NSEventModifierFlags::Shift),
        (held.option, NSEventModifierFlags::Option),
        (held.command, NSEventModifierFlags::Command),
    ] {
        if is_held {
            flags |= flag;
        }
    }
    flags
}

#[expect(unsafe_code, reason = "AppKit image conversion is an Objective-C API")]
fn picture(image: &NSImage) -> Option<Picture> {
    let bitmap = NSBitmapImageRep::imageRepWithData(&*image.TIFFRepresentation()?)?;
    // SAFETY: an empty property dictionary is valid for every file type.
    let data = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(Picture {
        png: data.to_vec(),
        width: u32::try_from(bitmap.pixelsWide()).ok()?,
        height: u32::try_from(bitmap.pixelsHigh()).ok()?,
    })
}

/// What tells one key event from another, also after a trip through the event
/// queue, which makes a new event.
#[derive(Clone, Copy, Debug)]
struct KeyMark {
    time: f64,
    code: u16,
}

impl KeyMark {
    /// The event queue rounds times to the nanosecond.
    const ROUNDING: f64 = 1e-6;

    fn of(event: &NSEvent) -> Self {
        Self { time: event.timestamp(), code: event.keyCode() }
    }

    fn matches(self, other: Self) -> bool {
        self.code == other.code && (self.time - other.time).abs() < Self::ROUNDING
    }
}

/// Whether a menu that opens now is the agent's doing. A busy page may handle
/// input, and open the menu, long after it was sent.
#[derive(Clone, Default)]
struct ExpectedMenu {
    sent: Rc<Cell<usize>>,
    handled: Rc<Cell<usize>>,
    until: Rc<Cell<Option<Instant>>>,
}

impl ExpectedMenu {
    fn expect(&self) {
        self.sent.set(self.sent.get().wrapping_add(1));
    }

    /// Call the result once the page has handled everything sent so far.
    fn asked(&self) -> impl Fn() + 'static {
        let (menu, sent) = (self.clone(), self.sent.get());
        move || {
            // A late answer about earlier input changes nothing.
            if menu.handled.get() < sent {
                menu.caught_up_with(sent);
            }
        }
    }

    /// Control ended, so nobody asks any more whether the page handled the
    /// last input. Menus that open later are the user's.
    fn stop_waiting(&self) {
        if self.handled != self.sent {
            self.caught_up_with(self.sent.get());
        }
    }

    fn caught_up_with(&self, sent: usize) {
        self.handled.set(sent);
        self.until.set(Some(Instant::now() + MENU_WINDOW));
    }

    fn is_expected(&self) -> bool {
        self.sent != self.handled || self.until.get().is_some_and(|until| Instant::now() <= until)
    }
}

/// Keeps what the agent does inside the page.
pub(super) struct InputGuards {
    sent: Rc<RefCell<VecDeque<KeyMark>>>,
    menus: ExpectedMenu,
    key_monitor: Option<Retained<AnyObject>>,
    menu_observer: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

#[expect(unsafe_code, reason = "AppKit event monitors are Objective-C APIs")]
impl InputGuards {
    pub(super) fn new() -> Self {
        let sent: Rc<RefCell<VecDeque<KeyMark>>> = Rc::default();
        let known = sent.clone();
        let keep_or_drop = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: AppKit passes a live event.
            let seen = KeyMark::of(unsafe { event.as_ref() });
            let ours = known.borrow().iter().any(|sent| sent.matches(seen));
            if ours { std::ptr::null_mut() } else { event.as_ptr() }
        });
        // SAFETY: the block returns the event it was given, or null.
        let key_monitor = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::KeyDown | NSEventMask::KeyUp,
                &keep_or_drop,
            )
        };
        let menus = ExpectedMenu::default();
        let expected = menus.clone();
        let own_keys = sent.clone();
        let close_menu = RcBlock::new(move |notification: NonNull<NSNotification>| {
            if !expected.is_expected() {
                return;
            }
            // SAFETY: AppKit passes a live notification.
            let menu = unsafe { notification.as_ref() }.object();
            if let Some(menu) = menu.and_then(|menu| menu.downcast::<NSMenu>().ok())
                && !belongs_to_menu_bar(&menu)
            {
                dismiss_menu(&own_keys);
            }
        });
        // SAFETY: the block takes the one notification documented. No queue
        // means it runs where AppKit posts it, on the main thread.
        let menu_observer = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(NSMenuDidBeginTrackingNotification),
                None,
                None,
                &close_menu,
            )
        };
        Self { sent, menus, key_monitor, menu_observer }
    }

    fn remember(&self, event: &NSEvent) {
        remember(&self.sent, event);
    }
}

#[expect(unsafe_code, reason = "AppKit observers must be removed by hand")]
impl Drop for InputGuards {
    fn drop(&mut self) {
        // SAFETY: both were returned by the matching `add` call.
        unsafe {
            if let Some(monitor) = &self.key_monitor {
                NSEvent::removeMonitor(monitor);
            }
            let observer: &AnyObject = self.menu_observer.as_ref();
            NSNotificationCenter::defaultCenter().removeObserver(observer);
        }
    }
}

fn remember(sent: &RefCell<VecDeque<KeyMark>>, event: &NSEvent) {
    let mut sent = sent.borrow_mut();
    if sent.len() == REMEMBERED_KEYS {
        let _forgotten = sent.pop_front();
    }
    sent.push_back(KeyMark::of(event));
}

/// Close the open menu with Escape. `cancelTracking` leaves it open in this
/// app. The key is remembered first, so it goes nowhere if the menu closed by
/// itself.
fn dismiss_menu(sent: &RefCell<VecDeque<KeyMark>>) {
    let escape = NSString::from_str("\u{1b}");
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::ZERO,
        NSEventModifierFlags::empty(),
        NSProcessInfo::processInfo().systemUptime(),
        0,
        None,
        &escape,
        &escape,
        false,
        ESCAPE,
    );
    if let (Some(event), Some(mtm)) = (event, MainThreadMarker::new()) {
        remember(sent, &event);
        NSApplication::sharedApplication(mtm).postEvent_atStart(&event, true);
    }
}

/// Whether the user opened `menu` from the menu bar.
#[expect(unsafe_code, reason = "AppKit menus are Objective-C objects")]
fn belongs_to_menu_bar(menu: &NSMenu) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let mut root = menu.retain();
    // SAFETY: a plain getter on a live menu, on the main thread.
    while let Some(parent) = unsafe { root.supermenu() } {
        root = parent;
    }
    NSApplication::sharedApplication(mtm).mainMenu().is_some_and(|bar| bar == root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_mark_survives_rounding_but_tells_keys_apart() {
        let sent = KeyMark { time: 121_171.799_132_541_68, code: 53 };
        assert!(sent.matches(KeyMark { time: 121_171.799_132_541, ..sent }));
        assert!(!sent.matches(KeyMark { code: 36, ..sent }));
        assert!(!sent.matches(KeyMark { time: sent.time + 0.000_1, ..sent }));
    }

    #[test]
    fn a_menu_is_expected_until_the_page_has_caught_up() {
        let menu = ExpectedMenu::default();
        assert!(!menu.is_expected());
        menu.expect();
        let first = menu.asked();
        menu.expect();
        let second = menu.asked();
        // The answer about the first event says nothing about the second.
        first();
        menu.until.set(None);
        assert!(menu.is_expected());
        second();
        assert!(menu.is_expected());
        menu.until.set(None);
        assert!(!menu.is_expected());
    }

    #[test]
    fn menus_belong_to_the_user_again_after_control_ends() {
        let menu = ExpectedMenu::default();
        menu.expect();
        let late = menu.asked();
        menu.expect();
        menu.stop_waiting();
        assert!(menu.is_expected(), "the last input may still open one");
        menu.until.set(None);
        assert!(!menu.is_expected());
        late();
        assert!(!menu.is_expected());
        menu.stop_waiting();
        assert!(!menu.is_expected(), "nothing was sent since");
    }

    /// Runs the field check on a made-up page whose focus is `depth` web
    /// components deep, in an input of `kind`.
    #[expect(unsafe_code, reason = "JavaScriptCore is an Objective-C API")]
    fn field_at(depth: usize, kind: &str) -> String {
        let script = format!(
            r#"
            function Document() {{}}
            Object.defineProperty(Document.prototype, "activeElement", {{ get() {{ return this.focus; }} }});
            const document = new Document();
            document.createElement = () => ({{ attachShadow() {{ this.shadowRoot = {{}}; }} }});
            const getComputedStyle = () => ({{}});
            const element = (rest) => ({{ ownerDocument: document, getAttribute: () => null, ...rest }});
            document.focus = element({{ localName: "input", type: "{kind}" }});
            for (let level = 0; level < {depth}; level += 1) {{
              document.focus = element({{ localName: "x-box", shadowRoot: {{ activeElement: document.focus }} }});
            }}
            (() => {{ {FIELD_SCRIPT} }})();
            "#
        );
        // WebKit brings JavaScriptCore along.
        let class = AnyClass::get(c"JSContext").unwrap();
        // SAFETY: a plain constructor, then `evaluateScript:`, which takes a
        // string and returns a value, and the value's `toString`.
        let answer: Retained<NSString> = unsafe {
            let context: Retained<AnyObject> = msg_send![class, new];
            let value: Retained<AnyObject> = msg_send![&*context, evaluateScript: &*NSString::from_str(&script)];
            msg_send![&*value, toString]
        };
        answer.to_string()
    }

    #[test]
    fn a_password_field_is_found_however_deep_it_is() {
        for depth in [0, 1, 15, 16, 17, 200] {
            assert_eq!(field_at(depth, "password"), "secret", "{depth}");
            assert_eq!(field_at(depth, "text"), "text", "{depth}");
        }
    }

    #[test]
    fn an_unexpected_answer_counts_as_a_secret() {
        assert_eq!(FocusedField::from_script(Some("text")), FocusedField::Text);
        assert_eq!(FocusedField::from_script(Some("none")), FocusedField::Other);
        for answer in [None, Some("secret"), Some("opaque"), Some(""), Some("TEXT")] {
            assert_eq!(FocusedField::from_script(answer), FocusedField::Secret, "{answer:?}");
        }
    }
}
