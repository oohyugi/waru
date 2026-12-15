use std::time::{Duration, Instant};
use waru_core::{live::Input, *};
use waru_ios::IosInspector;
fn main() -> Result<()> {
    let serial = std::env::args().nth(1).expect("ios:<UDID>");
    let ios = IosInspector::discover();
    let live = ios.start_live(&serial)?;
    let result = (|| {
        let end = Instant::now() + Duration::from_secs(20);
        while live.latest().is_none() {
            if Instant::now() > end {
                return Err(InspectError::new("timeout", "No frame"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let count = live.state.lock().unwrap().frames_received;
        let t = Instant::now();
        std::thread::sleep(Duration::from_secs(3));
        println!(
            "Animated video: {:.1} fps",
            (live.state.lock().unwrap().frames_received - count) as f32 / t.elapsed().as_secs_f32()
        );
        let f = live.latest().unwrap();
        let x = (f.native_width / 2) as i32;
        let y = (f.native_height / 2) as i32;
        let started = Instant::now();
        live.send(Input::Touch { x, y, down: true })?;
        let mut seen = false;
        while started.elapsed() < Duration::from_secs(2) {
            if let Some(f) = live.latest() {
                let i = ((f.height / 2 * f.width + f.width / 2) * 4) as usize;
                if f.bgra[i + 1] > 180 && f.bgra[i + 2] < 80 {
                    seen = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        println!(
            "Touch DOWN visible before release: {seen}, latency {:.1} ms",
            started.elapsed().as_secs_f64() * 1000.
        );
        if seen {
            live.send(Input::Touch {
                x: x + 150,
                y: y + 150,
                down: true,
            })?;
            let started = Instant::now();
            let mut moved = false;
            while started.elapsed() < Duration::from_secs(2) {
                if let Some(f) = live.latest() {
                    let i = ((f.height / 2 * f.width + f.width / 2) * 4) as usize;
                    if f.bgra[i] > 180 && f.bgra[i + 1] < 80 {
                        moved = true;
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            println!(
                "MOVE visible before release: {moved}, latency {:.1} ms",
                started.elapsed().as_secs_f64() * 1000.
            );
            if !moved {
                return Err(InspectError::new("input", "Drag did not reach device"));
            }
        }
        live.send(Input::Touch { x, y, down: false })?;
        std::thread::sleep(Duration::from_millis(500));
        if !seen {
            return Err(InspectError::new("input", "Touch was held until release"));
        }
        Ok(())
    })();
    live.stop();
    result
}
