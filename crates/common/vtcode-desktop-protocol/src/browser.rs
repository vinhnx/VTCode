//! Agent control of the page in the desktop app's Browser tab.
//!
//! The service asks with `browser/request` and the app answers with
//! `browser/respond`. The service decides whether the agent may act; the app
//! checks again at the moment of delivery, because only it knows which page is
//! showing. Payloads can hold page pixels, typed text, and full addresses, so
//! `Debug` leaves them out and neither side may log or persist them.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Screenshot bytes in one reply before encoding. Base64 adds a third, which
/// keeps the message inside [`MAX_FRAME_BYTES`](crate::MAX_FRAME_BYTES).
pub const MAX_BROWSER_PART_BYTES: usize = 512 * 1024;

/// Most parts one screenshot may take.
pub const MAX_BROWSER_PARTS: u32 = 16;

/// Longest text one action may type.
pub const MAX_BROWSER_TEXT_BYTES: usize = 64 * 1024;

/// One operation for the app to perform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserRequest {
    /// Session whose agent asks.
    pub session_id: String,
    /// Turn whose agent asks.
    pub turn_id: String,
    /// Identity the answer must repeat.
    pub request_id: String,
    /// One stretch of control. Once the user ends it, it stays ended.
    pub control_id: String,
    /// What to do.
    pub operation: BrowserOperation,
}

/// What the app should do. Origins are exact: scheme, host, and port.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BrowserOperation {
    /// Check `url`, or the open page without one, and name its origin. Loads
    /// nothing and gives no control.
    Begin {
        /// Address the agent wants to open.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
    /// Load an address on an origin the user approved, and wait for the page.
    Navigate {
        /// Address to load.
        url: String,
    },
    /// Capture the page if it is still on `origin`.
    Screenshot {
        /// Origin the user approved.
        origin: String,
        /// Part of the last screenshot to enlarge.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        region: Option<BrowserRegion>,
    },
    /// Deliver input if the page is still on `origin`.
    Act {
        /// Origin the user approved.
        origin: String,
        /// Input to deliver.
        action: BrowserAction,
    },
    /// Show the page full size beside the conversation, if there is room and
    /// the user has not made it small. The answer does not say which.
    Expand,
    /// Give control back. Needs no answer.
    End,
}

impl fmt::Debug for BrowserOperation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Begin { .. } => "Begin",
            Self::Navigate { .. } => "Navigate",
            Self::Screenshot { .. } => "Screenshot",
            Self::Act { .. } => "Act",
            Self::Expand => "Expand",
            Self::End => "End",
        })
    }
}

/// A position in the pixels of the last full screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserPoint {
    /// Distance from the left edge.
    pub x: u32,
    /// Distance from the top edge.
    pub y: u32,
}

/// A rectangle in the pixels of the last full screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserRegion {
    /// Corner nearest the origin.
    pub top_left: BrowserPoint,
    /// Opposite corner.
    pub bottom_right: BrowserPoint,
}

/// Mouse buttons the page can receive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserButton {
    /// Primary button.
    Left,
    /// Wheel button.
    Middle,
    /// Secondary button.
    Right,
}

/// Input for the page. A missing position means where the agent's pointer is.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BrowserAction {
    /// Click one or more times.
    Click {
        /// Where to click.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<BrowserPoint>,
        /// Button to click.
        button: BrowserButton,
        /// Number of clicks.
        count: u8,
        /// Keys held meanwhile.
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Press at the first point and release at the last.
    Drag {
        /// Points to pass, in order.
        path: Vec<BrowserPoint>,
        /// Keys held meanwhile.
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Move the pointer.
    Move {
        /// Destination.
        at: BrowserPoint,
        /// Keys held meanwhile.
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Turn the wheel. Positive values reveal content to the right and below.
    Scroll {
        /// Where to scroll.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<BrowserPoint>,
        /// Horizontal pixels.
        x: i32,
        /// Vertical pixels.
        y: i32,
        /// Keys held meanwhile.
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Press a key or a chord.
    Key {
        /// Key names in press order.
        keys: Vec<String>,
        /// Number of presses.
        repeat: u8,
        /// How long each press lasts.
        hold_ms: u32,
    },
    /// Hold the primary button down.
    Press,
    /// Let the primary button go.
    Release,
    /// Type text.
    Type {
        /// Text to insert.
        text: String,
    },
    /// Ask where the agent's pointer is.
    Pointer,
}

impl fmt::Debug for BrowserAction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Click { .. } => "Click",
            Self::Drag { .. } => "Drag",
            Self::Move { .. } => "Move",
            Self::Scroll { .. } => "Scroll",
            Self::Key { .. } => "Key",
            Self::Press => "Press",
            Self::Release => "Release",
            Self::Type { .. } => "Type",
            Self::Pointer => "Pointer",
        })
    }
}

/// The app's answer to one [`BrowserRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserReply {
    /// Session of the request.
    pub session_id: String,
    /// Turn of the request.
    pub turn_id: String,
    /// Identity of the request.
    pub request_id: String,
    /// What happened.
    pub outcome: BrowserOutcome,
}

/// What came of an operation.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BrowserOutcome {
    /// Input was delivered.
    Done,
    /// The origin to approve, or the one now showing.
    Page {
        /// Exact origin.
        origin: String,
    },
    /// Where the agent's pointer is.
    Pointer {
        /// Position in screenshot pixels.
        at: BrowserPoint,
    },
    /// One part of a PNG. Parts arrive in order, starting at zero.
    Part {
        /// Which part this is.
        index: u32,
        /// How many there are.
        total: u32,
        /// Base64 of at most [`MAX_BROWSER_PART_BYTES`].
        data: String,
    },
    /// Nothing was done.
    Refused {
        /// Why.
        reason: BrowserRefusal,
    },
}

impl fmt::Debug for BrowserOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Done => formatter.write_str("Done"),
            Self::Page { .. } => formatter.write_str("Page"),
            Self::Pointer { .. } => formatter.write_str("Pointer"),
            Self::Part { index, total, .. } => write!(formatter, "Part {index} of {total}"),
            Self::Refused { reason } => write!(formatter, "Refused({reason:?})"),
        }
    }
}

/// Why the app did not do what it was asked.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BrowserRefusal {
    /// The user took over, pressed Stop, or closed the page.
    ControlEnded,
    /// No page is open.
    NoPage,
    /// The browser may not open this address.
    Address,
    /// The page did not load.
    LoadFailed,
    /// The page moved to another origin, which needs its own approval.
    OriginChanged {
        /// Where the page is now.
        origin: String,
    },
    /// The focused field holds a secret, or cannot be inspected.
    SecretField,
    /// The agent may not send this input.
    Input,
    /// The page changed its size since the last screenshot, or none was taken,
    /// so positions mean nothing until the next one.
    Stale,
    /// The app could not do it.
    Failed,
}

impl fmt::Debug for BrowserRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::ControlEnded => "ControlEnded",
            Self::NoPage => "NoPage",
            Self::Address => "Address",
            Self::LoadFailed => "LoadFailed",
            Self::OriginChanged { .. } => "OriginChanged",
            Self::SecretField => "SecretField",
            Self::Input => "Input",
            Self::Stale => "Stale",
            Self::Failed => "Failed",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SECRET: &str = "marker-7f3a";

    fn request(operation: BrowserOperation) -> BrowserRequest {
        BrowserRequest {
            session_id: "s".into(),
            turn_id: "t".into(),
            request_id: "r".into(),
            control_id: "c".into(),
            operation,
        }
    }

    fn reply(outcome: BrowserOutcome) -> BrowserReply {
        BrowserReply {
            session_id: "s".into(),
            turn_id: "t".into(),
            request_id: "r".into(),
            outcome,
        }
    }

    #[test]
    fn requests_keep_their_wire_shape() {
        let click = request(BrowserOperation::Act {
            origin: "https://example.com".into(),
            action: BrowserAction::Click {
                at: Some(BrowserPoint { x: 3, y: 9 }),
                button: BrowserButton::Right,
                count: 2,
                modifiers: vec!["shift".into()],
            },
        });
        let wire = serde_json::to_value(&click).unwrap();
        assert_eq!(
            wire,
            json!({
                "sessionId": "s", "turnId": "t", "requestId": "r", "controlId": "c",
                "operation": {
                    "kind": "act", "origin": "https://example.com",
                    "action": {
                        "kind": "click", "at": {"x": 3, "y": 9}, "button": "right",
                        "count": 2, "modifiers": ["shift"],
                    },
                },
            })
        );
        assert_eq!(serde_json::from_value::<BrowserRequest>(wire).unwrap(), click);

        let begin: BrowserOperation = serde_json::from_value(json!({"kind": "begin"})).unwrap();
        assert_eq!(begin, BrowserOperation::Begin { url: None });
        assert!(serde_json::from_value::<BrowserOperation>(json!({"kind": "evaluate"})).is_err());
    }

    #[test]
    fn a_full_part_fits_one_frame() {
        let part = reply(BrowserOutcome::Part {
            index: 0,
            total: MAX_BROWSER_PARTS,
            data: "A".repeat(MAX_BROWSER_PART_BYTES.div_ceil(3) * 4),
        });
        let bytes = serde_json::to_vec(&part).unwrap().len();
        // Leave room for the JSON-RPC envelope and long identities.
        assert!(bytes + 4096 < crate::MAX_FRAME_BYTES, "{bytes}");
        let largest = MAX_BROWSER_PART_BYTES * usize::try_from(MAX_BROWSER_PARTS).unwrap();
        assert_eq!(largest, 8 * 1024 * 1024);
    }

    #[test]
    fn debug_output_holds_no_payload() {
        let url = format!("https://example.com/?q={SECRET}");
        let shown = [
            format!("{:?}", request(BrowserOperation::Begin { url: Some(url.clone()) })),
            format!("{:?}", request(BrowserOperation::Navigate { url })),
            format!(
                "{:?}",
                request(BrowserOperation::Act {
                    origin: SECRET.into(),
                    action: BrowserAction::Type { text: SECRET.into() },
                })
            ),
            format!("{:?}", BrowserAction::Key { keys: vec![SECRET.into()], repeat: 1, hold_ms: 0 }),
            format!("{:?}", reply(BrowserOutcome::Part { index: 0, total: 1, data: SECRET.into() })),
            format!("{:?}", reply(BrowserOutcome::Page { origin: SECRET.into() })),
            format!(
                "{:?}",
                reply(BrowserOutcome::Refused {
                    reason: BrowserRefusal::OriginChanged { origin: SECRET.into() },
                })
            ),
        ];
        for line in shown {
            assert!(!line.contains(SECRET), "{line}");
        }
    }

    #[test]
    fn a_client_without_browser_support_still_initializes() {
        let old = json!({
            "protocol": {"minimum": {"major": 1, "minor": 0}, "maximum": {"major": 1, "minor": 56}},
            "clientName": "x", "clientVersion": "1",
        });
        assert!(!serde_json::from_value::<crate::InitializeParams>(old).unwrap().browser);
    }
}
