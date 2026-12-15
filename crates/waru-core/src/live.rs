use crate::{Cancellation, InspectError, Result};
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

#[derive(Clone, Debug)]
pub enum Input {
    Touch { x: i32, y: i32, down: bool },
    Key(String),
    Text(String),
}
#[derive(Clone)]
pub struct LiveFrame {
    pub width: u32,
    pub height: u32,
    pub native_width: u32,
    pub native_height: u32,
    pub rotation: i32,
    pub sequence: u32,
    pub timestamp_us: u64,
    pub received_at: Instant,
    pub bgra: Vec<u8>,
}
impl LiveFrame {
    /// Whether two frames show the same UI, so a hierarchy captured on one can
    /// resolve a touch on the other. The status bar (clock, icons) and changes
    /// under 0.5% of sampled pixels (a blinking caret) are ignored.
    pub fn same_screen(&self, other: &LiveFrame) -> bool {
        if self.width != other.width
            || self.height != other.height
            || self.rotation != other.rotation
            || self.bgra.len() != other.bgra.len()
        {
            return false;
        }
        if self.sequence == other.sequence && self.timestamp_us == other.timestamp_us {
            return true;
        }
        const STEP: usize = 4;
        const CHANNEL_TOLERANCE: u8 = 24;
        let (w, h) = (self.width as usize, self.height as usize);
        let mut sampled = 0usize;
        let mut changed = 0usize;
        for y in (h * 6 / 100..h).step_by(STEP) {
            for x in (0..w).step_by(STEP) {
                let i = (y * w + x) * 4;
                sampled += 1;
                if self.bgra[i..i + 3]
                    .iter()
                    .zip(&other.bgra[i..i + 3])
                    .any(|(a, b)| a.abs_diff(*b) > CHANNEL_TOLERANCE)
                {
                    changed += 1;
                }
            }
        }
        changed * 200 <= sampled
    }
}
#[derive(Default)]
pub struct LiveState {
    pub frame: Option<Arc<LiveFrame>>,
    pub error: Option<String>,
    pub input_error: Option<String>,
    pub frames_received: u64,
}
#[derive(Clone)]
pub struct LiveHandle {
    pub state: Arc<Mutex<LiveState>>,
    pub cancel: Cancellation,
    input: Arc<dyn Fn(Input) -> Result<()> + Send + Sync>,
    stop_action: Option<Arc<dyn Fn() + Send + Sync>>,
}
impl LiveHandle {
    pub fn send(&self, input: Input) -> Result<()> {
        if self.cancel.is_cancelled() {
            return Err(InspectError::new(
                "live_stopped",
                "Device stream has stopped",
            ));
        }
        (self.input)(input)
    }
    pub fn new(
        state: Arc<Mutex<LiveState>>,
        cancel: Cancellation,
        input: impl Fn(Input) -> Result<()> + Send + Sync + 'static,
    ) -> Self {
        Self {
            state,
            cancel,
            input: Arc::new(input),
            stop_action: None,
        }
    }

    pub fn with_stop_action(mut self, action: impl Fn() + Send + Sync + 'static) -> Self {
        self.stop_action = Some(Arc::new(action));
        self
    }
    pub fn latest(&self) -> Option<Arc<LiveFrame>> {
        self.state.lock().ok()?.frame.clone()
    }
    pub fn stop(&self) {
        self.cancel.cancel();
        if let Some(action) = &self.stop_action {
            action();
        }
    }
}
