//! A run's report as one HTML file: opens in any browser without a server or a
//! network, to attach to a CI job or send to the team.
use crate::replay::{JunitCase, Outcome};

/// What one `waru run` did, for [`html`].
#[derive(Clone, Debug, Default)]
pub struct RunReport {
    pub project: String,
    /// `iOS`, `Android`.
    pub platform: String,
    /// The serial it ran on, and the AVD or simulator name when known.
    pub device: String,
    pub started_unix_ms: u64,
    pub cases: Vec<JunitCase>,
}

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Standard base64, for an image inside the page.
pub fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `2026-12-19 15:04 UTC` from Unix milliseconds.
pub fn utc(unix_ms: u64) -> String {
    let secs = unix_ms / 1000;
    let days = (secs / 86_400) as i64;
    let (h, m) = ((secs % 86_400) / 3600, (secs % 3600) / 60);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02} UTC")
}

fn seconds(s: f64) -> String {
    if s >= 60. {
        format!("{}m {:02}s", (s / 60.) as u64, (s % 60.) as u64)
    } else {
        format!("{s:.1}s")
    }
}

const STYLE: &str = r#"
:root{color-scheme:light dark;--bg:#f6f7f9;--card:#fff;--ink:#1c2128;--muted:#5f6b7a;--line:#e3e6ea;
--pass:#1a7f37;--pass-bg:#e8f5ec;--fail:#c62828;--fail-bg:#fdecec;--skip:#8a94a3;--accent:#3b5bdb}
@media (prefers-color-scheme:dark){:root{--bg:#0f1115;--card:#171a20;--ink:#e6e8eb;--muted:#98a2b3;--line:#2a2f37;
--pass:#4cc26e;--pass-bg:#15261b;--fail:#ff6b6b;--fail-bg:#2b1719;--skip:#6b7584;--accent:#8ea2ff}}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--ink);font:14px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,Helvetica,Arial,sans-serif}
.wrap{max-width:980px;margin:0 auto;padding:28px 20px 48px}
header{display:grid;grid-template-columns:1fr auto;gap:6px 24px;align-items:end;padding-bottom:20px;border-bottom:1px solid var(--line);margin-bottom:20px}
.brand{font-weight:800;letter-spacing:-.02em;color:var(--muted);grid-column:1/-1}
h1{margin:0;font-size:26px;letter-spacing:-.01em}
.meta{margin:0;color:var(--muted);grid-column:1}
.verdict{grid-row:2/4;grid-column:2;text-align:right}
.badge{display:inline-block;font-weight:800;font-size:15px;letter-spacing:.04em;padding:6px 14px;border-radius:999px}
.badge.pass{color:var(--pass);background:var(--pass-bg)}.badge.fail{color:var(--fail);background:var(--fail-bg)}
.tally{margin-top:6px;color:var(--muted);font-variant-numeric:tabular-nums}
.tally b.pass{color:var(--pass)}.tally b.fail{color:var(--fail)}
.bar{grid-column:1/-1;display:flex;height:6px;border-radius:3px;overflow:hidden;background:var(--line);margin-top:10px}
.bar i{display:block}.bar .p{background:var(--pass)}.bar .f{background:var(--fail)}
.toggle{position:absolute;opacity:0;pointer-events:none}
.filter{display:inline-flex;gap:8px;align-items:center;cursor:pointer;color:var(--muted);user-select:none;margin-bottom:14px}
.filter .box{width:30px;height:18px;border-radius:9px;background:var(--line);position:relative;transition:background .15s}
.filter .box::after{content:"";position:absolute;top:2px;left:2px;width:14px;height:14px;border-radius:50%;background:var(--card);transition:left .15s}
#failed-only:checked~.wrap .filter .box{background:var(--accent)}#failed-only:checked~.wrap .filter .box::after{left:14px}
#failed-only:focus-visible~.wrap .filter .box{outline:2px solid var(--accent);outline-offset:2px}
#failed-only:checked~.wrap .case.passed,#failed-only:checked~.wrap .feature.all-passed{display:none}
.feature{margin:0 0 22px}
.feature h2{display:flex;justify-content:space-between;align-items:baseline;font-size:15px;margin:0 0 8px;color:var(--muted);font-weight:600;text-transform:none}
.feature h2 span{font-weight:400;font-variant-numeric:tabular-nums}
.case{background:var(--card);border:1px solid var(--line);border-radius:10px;margin:0 0 8px;overflow:hidden}
.case.failed{border-color:color-mix(in srgb,var(--fail) 45%,var(--line))}
summary{list-style:none;display:flex;gap:10px;align-items:center;padding:11px 14px;cursor:pointer}
summary::-webkit-details-marker{display:none}
summary .name{flex:1;font-weight:600}
summary .why{color:var(--fail);font-weight:400;font-size:13px;display:block}
.time{color:var(--muted);font-variant-numeric:tabular-nums;white-space:nowrap;font-size:13px}
.mark{width:20px;height:20px;border-radius:50%;display:inline-grid;place-items:center;font-size:12px;font-weight:800;flex:none}
.pass>.mark,.mark.pass{color:var(--pass);background:var(--pass-bg)}
.fail>.mark,.mark.fail{color:var(--fail);background:var(--fail-bg)}
.skip>.mark{color:var(--skip);background:transparent;border:1px dashed var(--skip)}
ol{list-style:none;margin:0;padding:4px 14px 12px;border-top:1px solid var(--line)}
li{display:flex;gap:10px;align-items:flex-start;padding:7px 0;border-bottom:1px dashed var(--line)}
li:last-child{border-bottom:0}
li .mark{margin-top:1px}
li .body{flex:1;min-width:0}
.sentence{overflow-wrap:anywhere}
.n{color:var(--muted);font-variant-numeric:tabular-nums;margin-right:6px}
.detail{color:var(--muted);font-size:13px;overflow-wrap:anywhere}
li.fail .detail{color:var(--fail)}
li.skip .sentence{color:var(--skip)}
.tag{font-size:11px;color:var(--muted);border:1px solid var(--line);border-radius:4px;padding:0 5px;margin-left:6px;vertical-align:1px}
figure{margin:10px 0 2px}
figure img{max-width:260px;width:100%;border-radius:8px;border:1px solid var(--line);display:block}
figcaption{color:var(--muted);font-size:12px;margin-top:4px}
footer{color:var(--muted);font-size:12px;margin-top:28px}
@media (max-width:560px){header{grid-template-columns:1fr}.verdict{grid-row:auto;grid-column:1;text-align:left}}
@media print{.filter{display:none}details{break-inside:avoid}}
"#;

fn case_html(case: &JunitCase) -> String {
    let passed = case.failure.is_none();
    let mut out = format!(
        "<details class=\"case {}\"{}><summary><span class=\"mark {}\" aria-label=\"{}\">{}</span><span class=\"name\">{}{}</span><span class=\"time\">{}</span></summary><ol>",
        if passed { "passed" } else { "failed" },
        if passed { "" } else { " open" },
        if passed { "pass" } else { "fail" },
        if passed { "passed" } else { "failed" },
        if passed { "✓" } else { "✗" },
        esc(&case.name),
        case.failure
            .as_ref()
            .map(|why| format!("<span class=\"why\">{}</span>", esc(why)))
            .unwrap_or_default(),
        seconds(case.seconds),
    );
    for step in &case.steps {
        let (class, mark) = match step.outcome {
            Outcome::Passed => ("pass", "✓"),
            Outcome::Failed => ("fail", "✗"),
            Outcome::Skipped => ("skip", "–"),
        };
        let background = if step.index <= case.background {
            "<span class=\"tag\">Background</span>"
        } else {
            ""
        };
        let popups = if step.popups.is_empty() {
            String::new()
        } else {
            format!(
                "<div class=\"detail\">Closed: {}</div>",
                esc(&step.popups.join(", "))
            )
        };
        let figure = match (&case.screenshot, step.outcome) {
            (Some(jpeg), Outcome::Failed) => format!(
                "<figure><img alt=\"The screen when step {} failed\" src=\"data:image/jpeg;base64,{}\"><figcaption>The screen when this step failed</figcaption></figure>",
                step.index,
                base64(jpeg)
            ),
            _ => String::new(),
        };
        out.push_str(&format!(
            "<li class=\"{class}\"><span class=\"mark\">{mark}</span><div class=\"body\"><div class=\"sentence\"><span class=\"n\">{}.</span>{}{background}</div><div class=\"detail\">{}</div>{popups}{figure}</div><span class=\"time\">{}</span></li>",
            step.index,
            esc(&step.sentence),
            esc(&step.detail),
            seconds(step.duration_ms as f64 / 1000.)
        ));
    }
    let first = case.steps.len() + 1;
    for (i, sentence) in case.not_run.iter().enumerate() {
        out.push_str(&format!(
            "<li class=\"skip\"><span class=\"mark\" aria-label=\"not run\">–</span><div class=\"body\"><div class=\"sentence\"><span class=\"n\">{}.</span>{}</div><div class=\"detail\">Not run</div></div></li>",
            first + i,
            esc(sentence)
        ));
    }
    out.push_str("</ol></details>");
    out
}

/// The report of a run as one HTML page (images inside it), with features
/// in the order their first scenario ran and failed scenarios open.
pub fn html(report: &RunReport) -> String {
    let total = report.cases.len();
    let failed = report.cases.iter().filter(|c| c.failure.is_some()).count();
    let passed = total - failed;
    let ok = failed == 0;
    let time: f64 = report.cases.iter().map(|c| c.seconds).sum();
    let mut features: Vec<&str> = vec![];
    for case in &report.cases {
        if !features.contains(&case.feature.as_str()) {
            features.push(&case.feature);
        }
    }
    let pct = |n: usize| {
        if total == 0 {
            0.
        } else {
            n as f64 * 100. / total as f64
        }
    };
    let mut body = String::new();
    for feature in features {
        let of: Vec<&JunitCase> = report
            .cases
            .iter()
            .filter(|c| c.feature == feature)
            .collect();
        let good = of.iter().filter(|c| c.failure.is_none()).count();
        body.push_str(&format!(
            "<section class=\"feature{}\"><h2>{}<span>{good}/{} passed</span></h2>",
            if good == of.len() { " all-passed" } else { "" },
            esc(feature),
            of.len()
        ));
        for case in of {
            body.push_str(&case_html(case));
        }
        body.push_str("</section>");
    }
    let verdict = if ok { "PASSED" } else { "FAILED" };
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{verdict} · {project} · waru. report</title><style>{STYLE}</style></head><body>\
<input type=\"checkbox\" id=\"failed-only\" class=\"toggle\"><div class=\"wrap\">\
<header><div class=\"brand\">waru. report</div><h1>{project}</h1><p class=\"meta\">{platform} · {device} · {when} · {took}</p>\
<div class=\"verdict\"><span class=\"badge {vclass}\">{verdict}</span><div class=\"tally\"><b class=\"pass\">{passed}</b> passed · <b class=\"fail\">{failed}</b> failed · {total} run{plural}</div></div>\
<div class=\"bar\" role=\"img\" aria-label=\"{passed} passed, {failed} failed\"><i class=\"p\" style=\"width:{pp:.2}%\"></i><i class=\"f\" style=\"width:{fp:.2}%\"></i></div></header>\
<label class=\"filter\" for=\"failed-only\"><span class=\"box\"></span>Show failed only</label>\
<main>{body}</main><footer>Written by <code>waru run</code>. Each scenario, or row of a Scenario Outline, is one run; the steps under a failed one did not run.</footer></div></body></html>\n",
        project = esc(&report.project),
        platform = esc(&report.platform),
        device = esc(&report.device),
        when = utc(report.started_unix_ms),
        took = seconds(time),
        vclass = if ok { "pass" } else { "fail" },
        plural = if total == 1 { "" } else { "s" },
        pp = pct(passed),
        fp = pct(failed),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::StepResult;

    #[test]
    fn base64_and_dates() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc(1_797_692_635_382), "2026-12-19 15:03 UTC");
        assert_eq!(utc(951_782_400_000), "2000-02-29 00:00 UTC");
    }

    #[test]
    fn a_report_shows_each_run_and_why_it_failed() {
        let step = |index, outcome, sentence: &str| StepResult {
            index,
            sentence: sentence.into(),
            outcome,
            detail: if outcome == Outcome::Passed {
                "ok".into()
            } else {
                "Element text \"<Nothing>\" not visible".into()
            },
            duration_ms: 1500,
            popups: vec![],
        };
        let html = html(&RunReport {
            project: "Shop & Co".into(),
            platform: "iOS".into(),
            device: "iPhone 16 (ios:1)".into(),
            started_unix_ms: 0,
            cases: vec![
                JunitCase {
                    feature: "Cart".into(),
                    name: "Pay with <card> #1".into(),
                    seconds: 3.,
                    failure: Some("step 2: …".into()),
                    steps: vec![
                        step(1, Outcome::Passed, "the user opens the app \"Shop\""),
                        step(2, Outcome::Failed, "the user taps text \"Nothing\""),
                    ],
                    background: 1,
                    not_run: vec!["text \"Paid\" is visible".into()],
                    screenshot: Some(vec![1, 2, 3]),
                    ..Default::default()
                },
                JunitCase {
                    feature: "Login".into(),
                    name: "Sign in".into(),
                    seconds: 1.,
                    steps: vec![step(1, Outcome::Passed, "a")],
                    ..Default::default()
                },
            ],
        });
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<title>FAILED · Shop &amp; Co · waru. report</title>"));
        assert!(
            html.contains(
                "<b class=\"pass\">1</b> passed · <b class=\"fail\">1</b> failed · 2 runs"
            )
        );
        // The failed run is open, the passed one closed; features in run order.
        assert!(html.contains("<details class=\"case failed\" open>"));
        assert!(html.contains("<details class=\"case passed\">"));
        assert!(html.find(">Cart<").unwrap() < html.find(">Login<").unwrap());
        assert!(html.contains("<section class=\"feature all-passed\"><h2>Login"));
        assert!(html.contains("Pay with &lt;card&gt; #1"));
        assert!(html.contains("&quot;&lt;Nothing&gt;&quot; not visible"));
        assert!(html.contains("<span class=\"tag\">Background</span>"));
        assert!(html.contains("src=\"data:image/jpeg;base64,AQID\""));
        assert!(html.contains("<span class=\"n\">3.</span>text &quot;Paid&quot; is visible</div><div class=\"detail\">Not run"));
        // Nothing is loaded from elsewhere.
        assert!(!html.contains("http://") && !html.contains("https://"));
    }
}
