pub mod feature;
pub mod gherkin;
pub mod lang;
pub mod library;
pub mod live;
pub mod process;
pub mod project;
pub mod recording;
pub mod replay;
pub mod report;
pub mod scenario;
pub mod session;
pub mod tags;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, Debug, Serialize, PartialEq)]
pub enum ConnectionState {
    Ready,
    Offline,
    Unauthorized,
    Other(String),
}
#[derive(Clone, Debug, Serialize)]
pub struct Device {
    pub serial: String,
    pub model: String,
    pub state: ConnectionState,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestId {
    pub serial: String,
    pub generation: u64,
}
#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
#[derive(Clone, Debug)]
pub struct InspectError {
    pub code: &'static str,
    pub message: String,
}
impl InspectError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
impl std::fmt::Display for InspectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for InspectError {}
pub type Result<T> = std::result::Result<T, InspectError>;

#[derive(Clone, Copy, Debug, Serialize, serde::Deserialize, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}
impl Rect {
    pub fn width(self) -> f32 {
        self.right - self.left
    }
    pub fn height(self) -> f32 {
        self.bottom - self.top
    }
    pub fn valid(self) -> bool {
        [self.left, self.top, self.right, self.bottom]
            .iter()
            .all(|x| x.is_finite())
            && self.width() > 0.
            && self.height() > 0.
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        self.valid() && x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
    pub fn intersects_image(self, w: u32, h: u32) -> bool {
        self.valid()
            && self.right > 0.
            && self.bottom > 0.
            && self.left < w as f32
            && self.top < h as f32
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct UiNode {
    pub id: usize,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub depth: usize,
    pub bounds: Option<Rect>,
    pub attributes: BTreeMap<String, String>,
}
impl UiNode {
    pub fn attr(&self, key: &str) -> &str {
        self.attributes.get(key).map(String::as_str).unwrap_or("")
    }
    pub fn label(&self) -> String {
        for key in ["text", "content-desc", "resource-id"] {
            if !self.attr(key).is_empty() {
                return self.attr(key).into();
            }
        }
        self.attr("class")
            .rsplit('.')
            .next()
            .unwrap_or("node")
            .into()
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct Hierarchy {
    pub nodes: Vec<UiNode>,
    pub roots: Vec<usize>,
    pub rotation: Option<u8>,
}
impl Hierarchy {
    pub fn visible_rows(&self, expanded: &std::collections::HashSet<usize>) -> Vec<usize> {
        let mut rows = Vec::new();
        let mut stack: Vec<_> = self.roots.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            rows.push(id);
            if expanded.contains(&id) {
                stack.extend(self.nodes[id].children.iter().rev().copied());
            }
        }
        rows
    }
    pub fn hits(&self, x: f32, y: f32, w: u32, h: u32) -> Vec<usize> {
        let mut nodes: Vec<_> = self
            .nodes
            .iter()
            .filter(|n| {
                n.bounds
                    .is_some_and(|b| b.intersects_image(w, h) && b.contains(x, y))
            })
            .collect();
        nodes.sort_by(|a, b| {
            b.depth
                .cmp(&a.depth)
                .then_with(|| {
                    let area =
                        |n: &UiNode| n.bounds.map(|b| b.width() * b.height()).unwrap_or(f32::MAX);
                    area(a).total_cmp(&area(b))
                })
                .then(a.id.cmp(&b.id))
        });
        nodes.into_iter().map(|n| n.id).collect()
    }
}
#[derive(Clone)]
pub struct Screenshot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
#[derive(Clone)]
pub struct Timed<T> {
    pub value: T,
    pub started: SystemTime,
    pub duration: Duration,
}
#[derive(Clone)]
pub struct CaptureOutcome {
    pub request: RequestId,
    pub screenshot: Result<Timed<Screenshot>>,
    pub hierarchy: Result<Timed<Hierarchy>>,
    pub started: SystemTime,
    pub duration: Duration,
    pub cancelled: bool,
}
impl CaptureOutcome {
    pub fn mapping_available(&self) -> bool {
        match (&self.screenshot, &self.hierarchy) {
            (Ok(image), Ok(tree)) => {
                // Natural portrait and landscape share rotation 0 coordinates.
                tree.value.rotation == Some(0)
                    && tree.value.nodes.iter().any(|n| {
                        n.bounds.is_some_and(|b| {
                            b.intersects_image(image.value.width, image.value.height)
                        })
                    })
            }
            _ => false,
        }
    }
}
pub trait DeviceInspector: Send + Sync {
    fn list_devices(&self, cancel: &Cancellation) -> Result<Vec<Device>>;
    fn screenshot(
        &self,
        serial: &str,
        cancel: &Cancellation,
        deadline: Instant,
    ) -> Result<Screenshot>;
    fn hierarchy(
        &self,
        serial: &str,
        cancel: &Cancellation,
        deadline: Instant,
    ) -> Result<Hierarchy>;
}
pub fn capture(
    driver: &dyn DeviceInspector,
    request: RequestId,
    cancel: &Cancellation,
) -> CaptureOutcome {
    let started = SystemTime::now();
    let clock = Instant::now();
    let deadline = clock + Duration::from_secs(45);
    fn timed<T>(f: impl FnOnce() -> Result<T>) -> Result<Timed<T>> {
        let started = SystemTime::now();
        let clock = Instant::now();
        f().map(|value| Timed {
            value,
            started,
            duration: clock.elapsed(),
        })
    }
    let hierarchy = timed(|| driver.hierarchy(&request.serial, cancel, deadline));
    let screenshot = if cancel.is_cancelled() {
        Err(InspectError::new("cancelled", "Capture cancelled"))
    } else {
        timed(|| driver.screenshot(&request.serial, cancel, deadline))
    };
    CaptureOutcome {
        request,
        screenshot,
        hierarchy,
        started,
        duration: clock.elapsed(),
        cancelled: cancel.is_cancelled(),
    }
}
#[derive(Clone, Copy, Debug)]
pub struct ViewportTransform {
    pub scale: f32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
impl ViewportTransform {
    pub fn fit(w: u32, h: u32, viewport: Rect) -> Option<Self> {
        if w == 0 || h == 0 || !viewport.valid() {
            return None;
        }
        let scale = (viewport.width() / w as f32).min(viewport.height() / h as f32);
        let width = w as f32 * scale;
        let height = h as f32 * scale;
        Some(Self {
            scale,
            x: viewport.left + (viewport.width() - width) / 2.,
            y: viewport.top + (viewport.height() - height) / 2.,
            width,
            height,
        })
    }
    pub fn image_point(self, x: f32, y: f32) -> Option<(f32, f32)> {
        if x < self.x || y < self.y || x >= self.x + self.width || y >= self.y + self.height {
            return None;
        }
        Some(((x - self.x) / self.scale, (y - self.y) / self.scale))
    }
    pub fn view_rect(self, r: Rect) -> Rect {
        Rect {
            left: self.x + r.left * self.scale,
            top: self.y + r.top * self.scale,
            right: self.x + r.right * self.scale,
            bottom: self.y + r.bottom * self.scale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn letterbox_and_inverse() {
        let t = ViewportTransform::fit(
            100,
            200,
            Rect {
                left: 20.,
                top: 30.,
                right: 420.,
                bottom: 430.,
            },
        )
        .unwrap();
        assert_eq!(t.image_point(21., 31.), None);
        let r = t.view_rect(Rect {
            left: 25.,
            top: 50.,
            right: 50.,
            bottom: 100.,
        });
        assert_eq!(t.image_point(r.left, r.top), Some((25., 50.)));
        assert!(
            !Rect {
                left: 2.,
                top: 0.,
                right: 1.,
                bottom: 2.
            }
            .valid()
        );
    }
    #[test]
    fn hit_test_prefers_depth_then_area_and_excludes_invalid() {
        let node = |id, depth, bounds| UiNode {
            id,
            parent: None,
            children: vec![],
            depth,
            bounds: Some(bounds),
            attributes: BTreeMap::new(),
        };
        let rect = Rect {
            left: 0.,
            top: 0.,
            right: 100.,
            bottom: 200.,
        };
        let h = Hierarchy {
            nodes: vec![
                node(0, 0, rect),
                node(1, 1, rect),
                node(2, 1, Rect { right: 50., ..rect }),
                node(3, 9, Rect { right: 0., ..rect }),
            ],
            roots: vec![0],
            rotation: Some(0),
        };
        assert_eq!(h.hits(20., 20., 100, 200), vec![2, 1, 0]);
    }
    struct Fake;
    impl DeviceInspector for Fake {
        fn list_devices(&self, _: &Cancellation) -> Result<Vec<Device>> {
            Ok(vec![])
        }
        fn hierarchy(&self, _: &str, _: &Cancellation, _: Instant) -> Result<Hierarchy> {
            Err(InspectError::new("xml", "bad tree"))
        }
        fn screenshot(&self, _: &str, _: &Cancellation, _: Instant) -> Result<Screenshot> {
            Ok(Screenshot {
                width: 1,
                height: 2,
                rgba: vec![0; 8],
            })
        }
    }
    #[test]
    fn partial_capture_never_enables_mapping() {
        let outcome = capture(
            &Fake,
            RequestId {
                serial: "a".into(),
                generation: 1,
            },
            &Cancellation::default(),
        );
        assert!(outcome.screenshot.is_ok());
        assert!(outcome.hierarchy.is_err());
        assert!(!outcome.mapping_available());
    }
    #[test]
    fn natural_landscape_maps_but_rotated_capture_does_not() {
        let now = SystemTime::now();
        let mut outcome = CaptureOutcome {
            request: RequestId {
                serial: "landscape".into(),
                generation: 1,
            },
            screenshot: Ok(Timed {
                value: Screenshot {
                    width: 1200,
                    height: 800,
                    rgba: vec![],
                },
                started: now,
                duration: Duration::ZERO,
            }),
            hierarchy: Ok(Timed {
                value: Hierarchy {
                    nodes: vec![UiNode {
                        id: 0,
                        parent: None,
                        children: vec![],
                        depth: 0,
                        bounds: Some(Rect {
                            left: 0.,
                            top: 0.,
                            right: 1200.,
                            bottom: 800.,
                        }),
                        attributes: BTreeMap::new(),
                    }],
                    roots: vec![0],
                    rotation: Some(0),
                },
                started: now,
                duration: Duration::ZERO,
            }),
            started: now,
            duration: Duration::ZERO,
            cancelled: false,
        };
        assert!(outcome.mapping_available());
        let transform = ViewportTransform::fit(
            1200,
            800,
            Rect {
                left: 0.,
                top: 0.,
                right: 600.,
                bottom: 600.,
            },
        )
        .unwrap();
        assert_eq!(transform.image_point(300., 300.), Some((600., 400.)));
        outcome.hierarchy.as_mut().unwrap().value.rotation = Some(1);
        assert!(!outcome.mapping_available());
    }
}
