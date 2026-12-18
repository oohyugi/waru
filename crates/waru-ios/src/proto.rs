//! Wire subset of idb.proto (CompanionService) that waru. uses. Field tags match idb.proto.
#![allow(dead_code)]

#[derive(Clone, PartialEq, prost::Message)]
pub struct Point {
    #[prost(double, tag = "1")]
    pub x: f64,
    #[prost(double, tag = "2")]
    pub y: f64,
}

// describe
#[derive(Clone, PartialEq, prost::Message)]
pub struct TargetDescriptionRequest {
    #[prost(bool, tag = "1")]
    pub fetch_diagnostics: bool,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct TargetDescriptionResponse {
    #[prost(message, optional, tag = "1")]
    pub target_description: Option<TargetDescription>,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct TargetDescription {
    #[prost(string, tag = "1")]
    pub udid: String,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(message, optional, tag = "3")]
    pub screen_dimensions: Option<ScreenDimensions>,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct ScreenDimensions {
    #[prost(uint64, tag = "1")]
    pub width: u64,
    #[prost(uint64, tag = "2")]
    pub height: u64,
    #[prost(double, tag = "3")]
    pub density: f64,
}

// accessibility_info
pub const ACCESSIBILITY_NESTED: i32 = 1;
#[derive(Clone, PartialEq, prost::Message)]
pub struct AccessibilityInfoRequest {
    #[prost(message, optional, tag = "2")]
    pub point: Option<Point>,
    #[prost(int32, tag = "3")]
    pub format: i32,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct AccessibilityInfoResponse {
    #[prost(string, tag = "1")]
    pub json: String,
}

// list_apps
#[derive(Clone, PartialEq, prost::Message)]
pub struct ListAppsRequest {
    #[prost(bool, tag = "1")]
    pub suppress_process_state: bool,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct ListAppsResponse {
    #[prost(message, repeated, tag = "1")]
    pub apps: Vec<InstalledAppInfo>,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct InstalledAppInfo {
    #[prost(string, tag = "1")]
    pub bundle_id: String,
    #[prost(string, tag = "2")]
    pub name: String,
}

// hid
pub const DOWN: i32 = 0;
pub const UP: i32 = 1;
pub const BUTTON_HOME: i32 = 1;
#[derive(Clone, PartialEq, prost::Message)]
pub struct Touch {
    #[prost(message, optional, tag = "1")]
    pub point: Option<Point>,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct Button {
    #[prost(int32, tag = "1")]
    pub button: i32,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct KeyCode {
    #[prost(uint64, tag = "1")]
    pub keycode: u64,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct Action {
    #[prost(oneof = "action::Kind", tags = "1,2,3")]
    pub kind: Option<action::Kind>,
}
pub mod action {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Kind {
        #[prost(message, tag = "1")]
        Touch(super::Touch),
        #[prost(message, tag = "2")]
        Button(super::Button),
        #[prost(message, tag = "3")]
        Key(super::KeyCode),
    }
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct Press {
    #[prost(message, optional, tag = "1")]
    pub action: Option<Action>,
    #[prost(int32, tag = "2")]
    pub direction: i32,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct Swipe {
    #[prost(message, optional, tag = "1")]
    pub start: Option<Point>,
    #[prost(message, optional, tag = "2")]
    pub end: Option<Point>,
    #[prost(double, tag = "5")]
    pub delta: f64,
    #[prost(double, tag = "6")]
    pub duration: f64,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct Delay {
    #[prost(double, tag = "1")]
    pub duration: f64,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct HidEvent {
    #[prost(oneof = "hid_event::Kind", tags = "1,2,3")]
    pub kind: Option<hid_event::Kind>,
}
pub mod hid_event {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Kind {
        #[prost(message, tag = "1")]
        Press(super::Press),
        #[prost(message, tag = "2")]
        Swipe(super::Swipe),
        #[prost(message, tag = "3")]
        Delay(super::Delay),
    }
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct HidResponse {}

// video_stream
pub const VIDEO_RBGA: i32 = 1;
#[derive(Clone, PartialEq, prost::Message)]
pub struct VideoStreamRequest {
    #[prost(oneof = "video_stream_request::Control", tags = "1,2")]
    pub control: Option<video_stream_request::Control>,
}
pub mod video_stream_request {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Control {
        #[prost(message, tag = "1")]
        Start(super::VideoStart),
        #[prost(message, tag = "2")]
        Stop(super::VideoStop),
    }
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct VideoStart {
    #[prost(string, tag = "1")]
    pub file_path: String,
    #[prost(uint64, tag = "2")]
    pub fps: u64,
    #[prost(int32, tag = "3")]
    pub format: i32,
    #[prost(double, tag = "4")]
    pub compression_quality: f64,
    #[prost(double, tag = "5")]
    pub scale_factor: f64,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct VideoStop {}
#[derive(Clone, PartialEq, prost::Message)]
pub struct VideoStreamResponse {
    #[prost(oneof = "video_stream_response::Output", tags = "1,2")]
    pub output: Option<video_stream_response::Output>,
}
pub mod video_stream_response {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Output {
        #[prost(bytes, tag = "1")]
        LogOutput(Vec<u8>),
        #[prost(message, tag = "2")]
        Payload(super::Payload),
    }
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct Payload {
    #[prost(oneof = "payload::Source", tags = "1,2")]
    pub source: Option<payload::Source>,
}
pub mod payload {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Source {
        #[prost(string, tag = "1")]
        FilePath(String),
        #[prost(bytes, tag = "2")]
        Data(Vec<u8>),
    }
}

pub fn press(kind: action::Kind, down: bool) -> HidEvent {
    HidEvent {
        kind: Some(hid_event::Kind::Press(Press {
            action: Some(Action { kind: Some(kind) }),
            direction: if down { DOWN } else { UP },
        })),
    }
}
pub fn touch(x: f64, y: f64, down: bool) -> HidEvent {
    press(
        action::Kind::Touch(Touch {
            point: Some(Point { x, y }),
        }),
        down,
    )
}
pub fn delay(seconds: f64) -> HidEvent {
    HidEvent {
        kind: Some(hid_event::Kind::Delay(Delay { duration: seconds })),
    }
}
pub fn swipe(from: (f64, f64), to: (f64, f64), duration: f64) -> HidEvent {
    HidEvent {
        kind: Some(hid_event::Kind::Swipe(Swipe {
            start: Some(Point {
                x: from.0,
                y: from.1,
            }),
            end: Some(Point { x: to.0, y: to.1 }),
            delta: 0.,
            duration,
        })),
    }
}
pub fn button(button: i32) -> [HidEvent; 2] {
    [true, false].map(|down| press(action::Kind::Button(Button { button }), down))
}
fn key(code: u64, down: bool) -> HidEvent {
    press(action::Kind::Key(KeyCode { keycode: code }), down)
}

/// US keyboard HID usage codes, the same table as idb's `text_to_events`.
pub fn text(text: &str) -> Result<Vec<HidEvent>, char> {
    const SHIFT: u64 = 225;
    let mut events = Vec::new();
    for c in text.chars() {
        let (code, shifted) = match c {
            'a'..='z' => (4 + (c as u64 - 'a' as u64), false),
            'A'..='Z' => (4 + (c as u64 - 'A' as u64), true),
            '1'..='9' => (30 + (c as u64 - '1' as u64), false),
            '0' => (39, false),
            '\n' => (40, false),
            ' ' => (44, false),
            '-' => (45, false),
            '=' => (46, false),
            '[' => (47, false),
            ']' => (48, false),
            '\\' => (49, false),
            ';' => (51, false),
            '\'' => (52, false),
            '`' => (53, false),
            ',' => (54, false),
            '.' => (55, false),
            '/' => (56, false),
            '!' => (30, true),
            '@' => (31, true),
            '#' => (32, true),
            '$' => (33, true),
            '%' => (34, true),
            '^' => (35, true),
            '&' => (36, true),
            '*' => (37, true),
            '(' => (38, true),
            ')' => (39, true),
            '_' => (45, true),
            '+' => (46, true),
            '{' => (47, true),
            '}' => (48, true),
            '|' => (49, true),
            ':' => (51, true),
            '"' => (52, true),
            '~' => (53, true),
            '<' => (54, true),
            '>' => (55, true),
            '?' => (56, true),
            other => return Err(other),
        };
        if shifted {
            events.push(key(SHIFT, true));
        }
        events.push(key(code, true));
        events.push(key(code, false));
        if shifted {
            events.push(key(SHIFT, false));
        }
    }
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_maps_to_us_keycodes() {
        let events = text("aZ1!").unwrap();
        let codes: Vec<(u64, i32)> = events
            .iter()
            .map(|e| match &e.kind {
                Some(hid_event::Kind::Press(Press {
                    action:
                        Some(Action {
                            kind: Some(action::Kind::Key(KeyCode { keycode })),
                        }),
                    direction,
                })) => (*keycode, *direction),
                _ => panic!("not a key press"),
            })
            .collect();
        assert_eq!(
            codes,
            [
                (4, DOWN),
                (4, UP),
                (225, DOWN),
                (29, DOWN),
                (29, UP),
                (225, UP),
                (30, DOWN),
                (30, UP),
                (225, DOWN),
                (30, DOWN),
                (30, UP),
                (225, UP)
            ]
        );
        assert_eq!(text("é").unwrap_err(), 'é');
    }
}
