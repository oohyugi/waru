use crate::{Hierarchy, Rect};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ElementCandidate {
    pub text: Option<String>,
    pub description: Option<String>,
    pub resource_id: Option<String>,
    pub class_name: String,
    pub bounds: Option<Rect>,
    pub unique_text: bool,
    pub unique_description: bool,
    pub snapshot_generation: u64,
    pub age_ms: u64,
    /// App that owns the element (`package` attribute).
    #[serde(default)]
    pub package: Option<String>,
    /// Password fields: typed values are never stored.
    #[serde(default)]
    pub password: bool,
    /// For a multi-line accessibility label (some UI frameworks merge a card's
    /// texts into one): a line of it that no other element on screen contains.
    #[serde(default)]
    pub label_line: Option<String>,
    /// For a tab (its label has a `Tab 2 dari 4` line): its name, when no other
    /// tab on screen has the same name.
    #[serde(default)]
    pub tab_name: Option<String>,
}
/// The first line of `label` (title first) that is quotable and contained in no
/// other element's text or label on screen, so `elemen yang mengandung "…"` finds
/// exactly this element.
fn unique_label_line(tree: &Hierarchy, id: usize, label: &str) -> Option<String> {
    label
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains(['"', '\\']))
        .find(|line| {
            !tree.nodes.iter().any(|n| {
                n.id != id
                    && (n.attr("content-desc").contains(line) || n.attr("text").contains(line))
            })
        })
        .map(str::to_string)
}
impl ElementCandidate {
    pub fn from_node(tree: &Hierarchy, id: usize, generation: u64, age_ms: u64) -> Option<Self> {
        let node = tree.nodes.get(id)?;
        let property = |k| {
            let v = node.attr(k);
            (!v.is_empty()).then(|| v.to_string())
        };
        let text = if node.attr("password") == "true" {
            None
        } else {
            property("text")
        };
        let description = property("content-desc");
        // A tapped row (e.g. a settings item) often has no text of its own; its title is
        // a child. Use the first descendant whose text is unique on screen, since tapping
        // that text lands inside the same row. Only for row- or card-sized elements: a
        // screen-sized container (wallpaper, workspace) would borrow unrelated text.
        let area = |b: Option<crate::Rect>| b.map_or(0., |b| b.width() * b.height());
        let screen = tree.nodes.iter().map(|n| area(n.bounds)).fold(0., f32::max);
        let row_sized = area(node.bounds) > 0. && area(node.bounds) <= screen * 0.25;
        let text = if text.is_none() && description.is_none() && row_sized {
            descendant_text(tree, id)
        } else {
            text
        };
        let label_line = description
            .as_deref()
            .filter(|d| d.contains('\n'))
            .and_then(|d| unique_label_line(tree, id, d));
        let tab_name = description
            .as_deref()
            .and_then(crate::scenario::tab_name)
            .filter(|name| {
                !name.contains(['"', '\\'])
                    && tree
                        .nodes
                        .iter()
                        .filter(|n| crate::scenario::tab_name(n.attr("content-desc")) == Some(name))
                        .count()
                        == 1
            })
            .map(str::to_string);
        Some(Self {
            label_line,
            tab_name,
            unique_text: text
                .as_ref()
                .is_some_and(|s| tree.nodes.iter().filter(|n| n.attr("text") == s).count() == 1),
            unique_description: description.as_ref().is_some_and(|s| {
                tree.nodes
                    .iter()
                    .filter(|n| n.attr("content-desc") == s)
                    .count()
                    == 1
            }),
            text,
            description,
            resource_id: property("resource-id"),
            class_name: node.attr("class").into(),
            bounds: node.bounds,
            snapshot_generation: generation,
            age_ms,
            package: property("package"),
            password: node.attr("password") == "true",
        })
    }
    pub fn selector(&self) -> Option<String> {
        let safe = |s: &str| !s.contains(['"', '\n', '\r', '\\']) && !s.is_empty();
        if self.unique_text
            && let Some(text) = &self.text
            && safe(text)
        {
            return Some(format!("teks \"{text}\""));
        }
        if self.unique_description
            && let Some(desc) = &self.description
            && safe(desc)
        {
            return Some(format!("\"{desc}\""));
        }
        None
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecordedAction {
    Tap {
        x: i32,
        y: i32,
    },
    LongPress {
        x: i32,
        y: i32,
        duration_ms: u64,
    },
    Swipe {
        from: (i32, i32),
        to: (i32, i32),
        duration_ms: u64,
    },
    EnterText {
        parameter: String,
        /// Typed value; absent for password fields.
        #[serde(default)]
        value: Option<String>,
    },
    Key {
        key: String,
    },
    AssertVisible,
    /// The app chosen before recording, started from a clean state.
    OpenApp {
        package: String,
        app: String,
    },
    /// Marks an element of a popup that may appear at any time; the next tap or
    /// Back closes it. Becomes an optional step (`… jika … muncul`).
    PopupTrigger,
    Checkpoint,
    Note {
        text: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionEvent {
    pub index: usize,
    pub at_ms: u64,
    pub action: RecordedAction,
    pub target: Option<ElementCandidate>,
    pub dispatch: String,
    pub screenshot: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ManualSession {
    pub schema_version: u32,
    pub id: String,
    pub title: String,
    pub serial: String,
    pub build: String,
    /// Acceptance criteria the session verifies, as written by QA (one per line).
    #[serde(default)]
    pub acceptance_criteria: String,
    pub initial_conditions: String,
    pub started_unix_ms: u64,
    pub duration_ms: u64,
    pub result: String,
    pub video_status: String,
    pub events: Vec<SessionEvent>,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Device screen size in pixels while recording; coordinates are relative to it.
    #[serde(default)]
    pub screen: Option<(u32, u32)>,
    /// Evidence only (video, screenshots, notes): no scenario is written.
    #[serde(default)]
    pub evidence_only: bool,
    /// The feature scenario this recording wrote its steps into; such a
    /// recording is the scenario's evidence, and writes no scenario files itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario: Option<ScenarioLink>,
}
/// A recording's scenario: feature file slug, scenario id, platform recorded on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScenarioLink {
    pub feature: String,
    pub id: String,
    pub platform: crate::feature::Platform,
}
fn descendant_text(tree: &Hierarchy, id: usize) -> Option<String> {
    let mut stack: Vec<usize> = tree.nodes.get(id)?.children.iter().rev().copied().collect();
    while let Some(child) = stack.pop() {
        let Some(node) = tree.nodes.get(child) else {
            continue;
        };
        let text = node.attr("text");
        if !text.is_empty()
            && node.attr("password") != "true"
            && tree.nodes.iter().filter(|n| n.attr("text") == text).count() == 1
        {
            return Some(text.to_string());
        }
        stack.extend(node.children.iter().rev().copied());
    }
    None
}
impl ManualSession {
    pub fn push(
        &mut self,
        at_ms: u64,
        action: RecordedAction,
        target: Option<ElementCandidate>,
        dispatch: &str,
        screenshot: Option<String>,
    ) {
        self.events.push(SessionEvent {
            index: self.events.len() + 1,
            at_ms,
            action,
            target,
            dispatch: dispatch.into(),
            screenshot,
        });
    }
    /// Readable draft scenario, tidied for replay. See [`crate::scenario`].
    pub fn gherkin(&self) -> String {
        crate::scenario::Scenario::from_session(self).gherkin()
    }
    pub fn json(&self) -> String {
        serde_json::to_string_pretty(self).expect("serializable session")
    }
    pub fn html(&self) -> String {
        let mut body = format!(
            "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>{}</title><style>body{{font:15px system-ui;background:#101917;color:#e6eee9;max-width:1000px;margin:40px auto;padding:0 24px}}h1{{color:#c5ef93}}video{{width:100%;max-height:580px;background:#000}}a{{color:#c5ef93}}article{{padding:16px 0;border-bottom:1px solid #334438}}pre{{white-space:pre-wrap;overflow-wrap:anywhere}}img{{max-width:280px;max-height:420px}}small{{color:#a8b7ac}}</style><h1>waru.</h1><h2>{}</h2><p>Manual result: <b>{}</b>{}</p><p>Device: {} · Duration: {:.1}s · Video: {}</p>{}{}<video controls src=\"evidence.mp4\"></video><p>{}<a href=\"session.json\">Session JSON</a></p><p>Manual evidence and selector candidates. Automation replay has not been verified. Video uses the host recording clock; checkpoint timestamps link to approximate video offsets.</p>",
            escape(&self.title),
            escape(&self.title),
            escape(&self.result),
            // Older recordings carry build and initial state; new ones leave them empty.
            if self.build.trim().is_empty() {
                String::new()
            } else {
                format!(" · Build: {}", escape(&self.build))
            },
            escape(&self.serial),
            self.duration_ms as f64 / 1000.,
            escape(&self.video_status),
            if self.initial_conditions.trim().is_empty() {
                String::new()
            } else {
                format!(
                    "<p>Initial conditions: {}</p>",
                    escape(&self.initial_conditions)
                )
            },
            if self.acceptance_criteria.trim().is_empty() {
                String::new()
            } else {
                format!(
                    "<p>Acceptance criteria:</p><pre>{}</pre>",
                    escape(self.acceptance_criteria.trim())
                )
            },
            // Only a recording that wrote its own scenario file links it.
            if self.evidence_only || self.scenario.is_some() {
                ""
            } else {
                "<a href=\"scenario.id.feature\">Draft scenario</a> · "
            }
        );
        for warning in &self.warnings {
            body.push_str(&format!("<p>{}</p>", escape(warning)));
        }
        for event in &self.events {
            let detail = serde_json::to_string_pretty(event).unwrap();
            body.push_str(&format!("<article><a href=\"#\" onclick=\"document.querySelector('video').currentTime={:.3};return false\">{:.2}s</a> · Event {}<pre>{}</pre>",event.at_ms as f64/1000.,event.at_ms as f64/1000.,event.index,escape(&detail)));
            if let Some(path) = &event.screenshot {
                body.push_str(&format!(
                    "<a href=\"{}\"><img src=\"{}\" alt=\"Screenshot {}\"></a>",
                    escape(path),
                    escape(path),
                    event.index
                ));
            }
            body.push_str("</article>");
        }
        body.push_str("</html>");
        body
    }
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
#[cfg(test)]
mod tests {
    use super::*;
    fn session() -> ManualSession {
        ManualSession {
            schema_version: 1,
            id: "test".into(),
            title: "Filter".into(),
            serial: "demo".into(),
            build: "unknown".into(),
            acceptance_criteria: String::new(),
            initial_conditions: String::new(),
            started_unix_ms: 0,
            duration_ms: 0,
            result: "not_assessed".into(),
            video_status: "not_recorded".into(),
            events: vec![],
            warnings: vec![],
            screen: None,
            evidence_only: false,
            scenario: None,
        }
    }
    fn target() -> ElementCandidate {
        ElementCandidate {
            text: Some("Unread".into()),
            description: None,
            resource_id: None,
            class_name: String::new(),
            bounds: None,
            unique_text: true,
            unique_description: false,
            snapshot_generation: 1,
            age_ms: 20,
            package: None,
            password: false,
            label_line: None,
            tab_name: None,
        }
    }
    #[test]
    fn quotes_and_html_cannot_inject_steps_or_report_markup() {
        let mut candidate = target();
        candidate.text = Some("A\"\nMaka passed".into());
        assert!(candidate.selector().is_none());
        let mut s = session();
        s.title = "<script>alert(1)</script>".into();
        assert!(!s.html().contains("<script>"));
    }
    #[test]
    fn row_without_text_uses_unique_descendant_text() {
        use crate::{Rect, UiNode};
        let node = |id, parent, children: Vec<usize>, text: &str, top: f32, bottom: f32| UiNode {
            id,
            parent,
            children,
            depth: 0,
            bounds: Some(Rect {
                left: 0.,
                top,
                right: 720.,
                bottom,
            }),
            attributes: [("text".to_string(), text.to_string())].into(),
        };
        let tree = Hierarchy {
            nodes: vec![
                node(0, None, vec![1], "", 0., 1280.),
                node(1, Some(0), vec![2, 3], "", 100., 250.),
                node(2, Some(1), vec![], "System", 110., 160.),
                node(3, Some(1), vec![], "Languages, gestures", 170., 240.),
            ],
            roots: vec![0],
            rotation: None,
        };
        let row = ElementCandidate::from_node(&tree, 1, 1, 0).unwrap();
        assert_eq!(row.selector().as_deref(), Some("teks \"System\""));
        // The screen-sized container does not borrow its children's text.
        assert_eq!(
            ElementCandidate::from_node(&tree, 0, 1, 0).unwrap().text,
            None
        );
    }
}
