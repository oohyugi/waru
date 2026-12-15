use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use waru_core::{
    live::Input,
    recording::VideoRecorder,
    replay::{Outcome, Runner},
    scenario::{AppBinding, Scenario},
    *,
};
use waru_ios::{IosDriver, IosInspector};
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let serial = args.get(1).expect("usage: probe ios:<UDID> [--exercise]");
    let ios = IosInspector::discover();
    let cancel = Cancellation::default();
    let tree = ios.hierarchy(serial, &cancel, Instant::now() + Duration::from_secs(20))?;
    let shot = ios.screenshot(serial, &cancel, Instant::now() + Duration::from_secs(20))?;
    println!(
        "Screenshot {}x{}, hierarchy {} nodes, apps {}",
        shot.width,
        shot.height,
        tree.nodes.len(),
        ios.launchable_apps(serial)?.len()
    );
    let live = ios.start_live(serial)?;
    let result = (|| {
        let end = Instant::now() + Duration::from_secs(35);
        while live.latest().is_none() && Instant::now() < end {
            if let Some(e) = &live.state.lock().unwrap().error {
                return Err(InspectError::new("stream", e.clone()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let f = live
            .latest()
            .ok_or_else(|| InspectError::new("stream", "No live frame"))?;
        println!(
            "Live {}x{} → native {}x{}",
            f.width, f.height, f.native_width, f.native_height
        );
        if args.iter().any(|a| a == "--exercise") {
            let dir = std::env::temp_dir().join(format!("waru-ios-probe-{}", std::process::id()));
            let recorder = VideoRecorder::start(live.clone(), &dir)?;
            let mut scenario = Scenario::parse_feature(
                "Fitur: iOS verification\n  Skenario: Settings\n    Diasumsikan pengguna membuka aplikasi \"Settings\"\n    Maka teks \"General\" terlihat\n    Ketika pengguna tap teks \"General\"\n    Maka teks \"About\" terlihat\n",
            );
            scenario.apps = BTreeMap::from([(
                "Settings".into(),
                AppBinding {
                    ios: Some("com.apple.Preferences".into()),
                    ..Default::default()
                },
            )]);
            let driver = IosDriver {
                inspector: ios.clone(),
                serial: serial.clone(),
            };
            let results = (0..scenario.steps.len())
                .map(|i| Runner::new(&driver, &scenario, &cancel).run_step(i))
                .collect::<Vec<_>>();
            for r in &results {
                println!("{:?}: {} · {}", r.outcome, r.sentence, r.detail);
            }
            live.send(Input::Key("GoHome".into()))?;
            std::thread::sleep(Duration::from_secs(2));
            let stats = recorder.finish()?;
            println!("Video {:?} at {}", stats, dir.display());
            if results.iter().any(|r| r.outcome != Outcome::Passed) {
                return Err(InspectError::new("replay", "iOS replay failed"));
            }
        } else {
            std::thread::sleep(Duration::from_secs(3));
        }
        println!(
            "Received {} frames",
            live.state.lock().unwrap().frames_received
        );
        Ok(())
    })();
    live.stop();
    std::thread::sleep(Duration::from_millis(200));
    result
}
