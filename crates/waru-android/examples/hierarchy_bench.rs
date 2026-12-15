//! Times repeated hierarchy dumps on a device:
//! `cargo run -p waru-android --example hierarchy_bench -- emulator-5554 10 [interval_ms]`.
//! Set `WARU_HIERARCHY=dump` to time the one-shot `uiautomator dump` path instead.
use std::time::{Duration, Instant};
use waru_android::AdbInspector;
use waru_core::{Cancellation, DeviceInspector};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let serial = args.get(1).map_or("emulator-5554", String::as_str);
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(10);
    let interval = Duration::from_millis(args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0));
    let driver = AdbInspector::discover();
    let mut times = Vec::new();
    for i in 0..count {
        let started = Instant::now();
        let result = driver.hierarchy(
            serial,
            &Cancellation::default(),
            started + Duration::from_secs(20),
        );
        let ms = started.elapsed().as_millis();
        match result {
            Ok(tree) => {
                println!("{i}: {} nodes in {ms} ms", tree.nodes.len());
                times.push(ms);
            }
            Err(e) => println!("{i}: failed in {ms} ms: {e}"),
        }
        std::thread::sleep(interval);
    }
    times.sort_unstable();
    if !times.is_empty() {
        println!(
            "ok {}/{count}, median {} ms, max {} ms",
            times.len(),
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
}
