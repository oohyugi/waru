use crate::IosInspector;
use std::time::{Duration, Instant};
use waru_core::{
    replay::{AppDriver, Element, Key, Screen},
    scenario::AppBinding,
    *,
};
#[derive(Clone)]
pub struct IosDriver {
    pub inspector: IosInspector,
    pub serial: String,
}
impl IosDriver {
    fn command(&self, args: &[&str], cancel: &Cancellation) -> Result<()> {
        self.inspector
            .command(
                &self.serial,
                args,
                cancel,
                Instant::now() + Duration::from_secs(30),
            )
            .map(drop)
    }
    pub(crate) fn gesture(
        &self,
        from: (f32, f32),
        to: (f32, f32),
        duration: f32,
        cancel: &Cancellation,
    ) -> Result<()> {
        let geometry = self.inspector.geometry(
            &self.serial,
            cancel,
            Instant::now() + Duration::from_secs(10),
        )?;
        let point = |(x, y): (f32, f32)| {
            (
                (x / geometry.scale).round().to_string(),
                (y / geometry.scale).round().to_string(),
            )
        };
        let (x, y) = point(from);
        let (tx, ty) = point(to);
        let duration = duration.clamp(0.05, 8.).to_string();
        if (from.0 - to.0).abs() + (from.1 - to.1).abs() < 12. {
            self.command(&["ui", "tap", &x, &y, "--duration", &duration], cancel)
        } else {
            self.command(
                &["ui", "swipe", &x, &y, &tx, &ty, "--duration", &duration],
                cancel,
            )
        }
    }
}
impl AppDriver for IosDriver {
    fn screen(&self, cancel: &Cancellation) -> Result<Screen> {
        let tree = self.inspector.hierarchy(
            &self.serial,
            cancel,
            Instant::now() + Duration::from_secs(20),
        )?;
        let (width, height) = tree
            .nodes
            .iter()
            .filter_map(|n| n.bounds)
            .fold((0f32, 0f32), |(w, h), b| (w.max(b.right), h.max(b.bottom)));
        Ok(Screen {
            width,
            height,
            elements: tree
                .nodes
                .iter()
                .filter_map(|n| {
                    Some(Element {
                        text: n.attr("text").into(),
                        label: n.attr("content-desc").into(),
                        bounds: n.bounds?,
                        scrollable: n.attr("scrollable") == "true",
                    })
                })
                .collect(),
        })
    }
    fn tap(&self, x: f32, y: f32, cancel: &Cancellation) -> Result<()> {
        self.gesture((x, y), (x, y), 0.05, cancel)
    }
    fn long_press(&self, x: f32, y: f32, cancel: &Cancellation) -> Result<()> {
        self.gesture((x, y), (x, y), 0.8, cancel)
    }
    fn swipe(&self, from: (f32, f32), to: (f32, f32), cancel: &Cancellation) -> Result<()> {
        self.gesture(from, to, 0.4, cancel)
    }
    fn type_text(&self, text: &str, cancel: &Cancellation) -> Result<()> {
        self.command(&["ui", "text", text], cancel)
    }
    fn press(&self, key: Key, cancel: &Cancellation) -> Result<()> {
        match key {
            Key::Home => self.command(&["ui", "button", "HOME"], cancel),
            Key::Back => Err(InspectError::new(
                "unsupported",
                "iOS has no system Back button. Record a tap on the app's back control or its swipe gesture.",
            )),
        }
    }
    fn open_app(
        &self,
        app: &str,
        binding: Option<&AppBinding>,
        cancel: &Cancellation,
    ) -> Result<()> {
        let id = if let Some(id) = binding.and_then(|b| b.ios.as_ref()) {
            id.clone()
        } else {
            let matches: Vec<_> = self
                .inspector
                .launchable_apps(&self.serial)?
                .into_iter()
                .filter(|(id, name)| name == app || id == app)
                .collect();
            if matches.len() != 1 {
                return Err(InspectError::new(
                    "app",
                    "Choose an installed iOS app or provide its bundle ID in scenario.json",
                ));
            }
            matches[0].0.clone()
        };
        // simctl launch --terminate-running-process gives recording/replay the same reset.
        let output = self.inspector.simctl(
            &[
                "launch",
                "--terminate-running-process",
                crate::udid(&self.serial)?,
                &id,
            ],
            cancel,
            Instant::now() + Duration::from_secs(45),
        )?;
        let pid = String::from_utf8_lossy(&output)
            .rsplit(':')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let deadline = Instant::now() + Duration::from_secs(45);
        while Instant::now() < deadline {
            if cancel.is_cancelled() {
                return Err(InspectError::new("cancelled", "App launch cancelled"));
            }
            if self
                .inspector
                .hierarchy(&self.serial, cancel, deadline)
                .is_ok_and(|tree| {
                    tree.nodes.iter().any(|n| {
                        n.parent.is_some() && n.attr("pid") == pid && !n.label().trim().is_empty()
                    })
                })
            {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err(InspectError::new(
            "timeout",
            "iOS app did not expose its foreground screen within 45 seconds",
        ))
    }
}
