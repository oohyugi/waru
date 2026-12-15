//! Android implementation of the platform-neutral replay driver: elements come from
//! the accessibility hierarchy (helper or `uiautomator dump`), input goes through
//! `adb shell input`, apps start through their launcher activity.
use crate::AdbInspector;
use std::{
    thread,
    time::{Duration, Instant},
};
use waru_core::{
    Cancellation, DeviceInspector, Hierarchy, InspectError, Result,
    replay::{AppDriver, Element, Key, Screen},
    scenario::AppBinding,
};

pub struct AndroidDriver {
    pub adb: AdbInspector,
    pub serial: String,
}

fn fail(message: impl Into<String>) -> InspectError {
    InspectError::new("replay", message)
}
/// Quotes for the device shell; `input text` reads `%s` as a space.
fn input_text_argument(text: &str) -> String {
    format!("'{}'", text.replace(' ', "%s").replace('\'', r"'\''"))
}
fn screen_from(tree: &Hierarchy) -> Screen {
    let (width, height) = tree
        .nodes
        .iter()
        .filter_map(|n| n.bounds)
        .fold((0f32, 0f32), |(w, h), b| (w.max(b.right), h.max(b.bottom)));
    Screen {
        width,
        height,
        elements: tree
            .nodes
            .iter()
            .filter_map(|n| {
                Some(Element {
                    text: if n.attr("password") == "true" {
                        String::new()
                    } else {
                        n.attr("text").into()
                    },
                    label: n.attr("content-desc").into(),
                    bounds: n.bounds?,
                    scrollable: n.attr("scrollable") == "true",
                })
            })
            .collect(),
    }
}

/// How long an opened app may take to show its first screen.
const OPEN_TIMEOUT: Duration = Duration::from_secs(45);

impl AndroidDriver {
    fn shell(&self, command: &str, cancel: &Cancellation) -> Result<String> {
        let out = self.adb.device_command(
            &self.serial,
            &["shell", command],
            cancel,
            Instant::now() + Duration::from_secs(20),
            1024 * 1024,
        )?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
    fn tree(&self, cancel: &Cancellation) -> Result<Hierarchy> {
        self.adb.hierarchy(
            &self.serial,
            cancel,
            Instant::now() + Duration::from_secs(10),
        )
    }
    fn wait_until(
        &self,
        timeout: Duration,
        cancel: &Cancellation,
        done: impl Fn(&Hierarchy) -> bool,
    ) -> Result<bool> {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if cancel.is_cancelled() {
                return Err(InspectError::new("cancelled", "Run stopped"));
            }
            if self.tree(cancel).is_ok_and(|t| done(&t)) {
                return Ok(true);
            }
            thread::sleep(Duration::from_millis(250));
        }
        Ok(false)
    }
    fn open_package(&self, package: &str, cancel: &Cancellation) -> Result<()> {
        self.shell(&format!("am force-stop {package}"), cancel)?;
        let out = self.shell(
            &format!("monkey -p {package} -c android.intent.category.LAUNCHER 1"),
            cancel,
        )?;
        if !out.contains("Events injected: 1") {
            return Err(fail(format!(
                "Aplikasi {package} tidak punya activity launcher"
            )));
        }
        // Generous: debug/profile builds on an emulator can sit on the splash
        // screen for half a minute.
        if self.wait_until(OPEN_TIMEOUT, cancel, |t| {
            t.nodes.iter().any(|n| n.attr("package") == package)
        })? {
            Ok(())
        } else {
            Err(fail(format!(
                "Aplikasi {package} tidak tampil dalam {} detik",
                OPEN_TIMEOUT.as_secs()
            )))
        }
    }
    /// No package for this device: press Home, open the app drawer and tap the icon.
    fn open_from_launcher(&self, app: &str, cancel: &Cancellation) -> Result<()> {
        let icon = |t: &Hierarchy| {
            t.nodes
                .iter()
                .find(|n| n.attr("text") == app || n.attr("content-desc") == app)
                .and_then(|n| n.bounds)
        };
        self.press(Key::Home, cancel)?;
        thread::sleep(Duration::from_millis(800));
        let mut bounds = self.tree(cancel).ok().as_ref().and_then(icon);
        if bounds.is_none() {
            let screen = self.screen(cancel)?;
            self.swipe(
                (screen.width / 2., screen.height * 0.85),
                (screen.width / 2., screen.height * 0.25),
                cancel,
            )?;
            thread::sleep(Duration::from_millis(800));
            bounds = self.tree(cancel).ok().as_ref().and_then(icon);
        }
        let b = bounds.ok_or_else(|| fail(format!("Ikon aplikasi \"{app}\" tidak ditemukan")))?;
        self.tap((b.left + b.right) / 2., (b.top + b.bottom) / 2., cancel)
    }
}

impl AppDriver for AndroidDriver {
    fn screen(&self, cancel: &Cancellation) -> Result<Screen> {
        Ok(screen_from(&self.tree(cancel)?))
    }
    fn tap(&self, x: f32, y: f32, cancel: &Cancellation) -> Result<()> {
        self.shell(&format!("input tap {x:.0} {y:.0}"), cancel)
            .map(drop)
    }
    fn long_press(&self, x: f32, y: f32, cancel: &Cancellation) -> Result<()> {
        self.shell(
            &format!("input swipe {x:.0} {y:.0} {x:.0} {y:.0} 800"),
            cancel,
        )
        .map(drop)
    }
    fn swipe(&self, from: (f32, f32), to: (f32, f32), cancel: &Cancellation) -> Result<()> {
        self.shell(
            &format!(
                "input swipe {:.0} {:.0} {:.0} {:.0} 400",
                from.0, from.1, to.0, to.1
            ),
            cancel,
        )
        .map(drop)
    }
    fn type_text(&self, text: &str, cancel: &Cancellation) -> Result<()> {
        if !text.is_ascii() {
            return Err(fail("adb input text hanya mendukung karakter ASCII"));
        }
        self.shell(&format!("input text {}", input_text_argument(text)), cancel)
            .map(drop)
    }
    fn press(&self, key: Key, cancel: &Cancellation) -> Result<()> {
        let code = match key {
            Key::Back => 4,
            Key::Home => 3,
        };
        self.shell(&format!("input keyevent {code}"), cancel)
            .map(drop)
    }
    fn open_app(
        &self,
        app: &str,
        binding: Option<&AppBinding>,
        cancel: &Cancellation,
    ) -> Result<()> {
        if let Some(package) = binding.and_then(|b| b.android.as_deref())
            && package
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
            && self
                .shell(&format!("pm path {package}"), cancel)?
                .contains("package:")
        {
            return self.open_package(package, cancel);
        }
        self.open_from_launcher(app, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_survives_the_device_shell() {
        assert_eq!(input_text_argument("a b"), "'a%sb'");
        assert_eq!(input_text_argument("it's"), r"'it'\''s'");
        assert_eq!(input_text_argument("$(reboot)"), "'$(reboot)'");
    }

    #[test]
    fn screen_uses_text_label_and_scrollable() {
        let xml = br#"<?xml version="1.0"?><hierarchy rotation="0"><node text="" content-desc="" scrollable="true" bounds="[0,0][720,1280]"><node text="System" content-desc="" bounds="[0,100][720,200]"/><node text="secret" password="true" bounds="[0,200][720,300]"/></node></hierarchy>"#;
        let screen = screen_from(&crate::parse_hierarchy(xml).unwrap());
        assert_eq!((screen.width, screen.height), (720., 1280.));
        assert!(screen.elements[0].scrollable);
        assert_eq!(screen.elements[1].text, "System");
        assert_eq!(screen.elements[2].text, "");
    }
}
