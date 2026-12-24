//! Local probes are generated after the group tap. Never broadcast test tones,
//! send recordings to the dashboard, or change the owner's playback volume.
use super::mixer::MixerSlot;
use encore_common::{dsp::StereoEq, room::*};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering::*},
    Arc, Mutex, OnceLock,
};
use tokio::sync::broadcast;

fn path() -> std::path::PathBuf {
    #[cfg(not(test))]
    {
        "/lsync/encore/room.json".into()
    }
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!("room-{}.json", std::process::id()))
    }
}
const WARMUP: usize = RATE * 2;
static ACTIVE: AtomicBool = AtomicBool::new(false);
static FRAME: AtomicUsize = AtomicUsize::new(0);
static CANCEL: AtomicBool = AtomicBool::new(false);
static MUTED: AtomicBool = AtomicBool::new(false);
static VOLUME: AtomicUsize = AtomicUsize::new(101);
static CAPTURE: Mutex<Vec<[i16; 2]>> = Mutex::new(Vec::new());
static GAINS: Mutex<Curve> = Mutex::new([0; 9]);
static VERSION: AtomicUsize = AtomicUsize::new(1);
static STATUS: OnceLock<Mutex<String>> = OnceLock::new();

pub fn volume(level: u8) {
    if VOLUME.swap(level as usize, AcqRel) != level as usize && active() {
        CANCEL.store(true, Release);
    }
}
pub fn mute(value: bool) {
    MUTED.store(value, Release);
    if value {
        CANCEL.store(true, Release);
    }
}
pub fn muted() -> bool {
    MUTED.load(Acquire)
}
pub fn active() -> bool {
    ACTIVE.load(Acquire)
}

pub fn capture(samples: &[i32]) {
    if !active() {
        return;
    }
    let frame = FRAME.load(Acquire);
    let position = frame.saturating_sub(WARMUP) % STEP;
    let quiet = (RATE..RATE + 18000).contains(&frame);
    let measuring = frame >= WARMUP && (12480..28800).contains(&position);
    if !quiet && !measuring {
        return;
    }
    if let Ok(mut buf) = CAPTURE.try_lock() {
        if buf.len() < 20000 {
            buf.extend(
                samples
                    .chunks_exact(2)
                    .map(|v| [(v[0] >> 16) as i16, (v[1] >> 16) as i16]),
            );
        }
    }
}

pub struct Output {
    eq: StereoEq,
    version: usize,
}
impl Output {
    pub fn new() -> Self {
        Self {
            eq: StereoEq::new(RATE as f32),
            version: 0,
        }
    }
    pub fn render(&mut self, buf: &mut [i32], playing: bool, leading: bool) -> bool {
        if active() {
            if playing
                || leading
                || MUTED.load(Acquire)
                || !(1..=55).contains(&VOLUME.load(Acquire))
            {
                CANCEL.store(true, Release);
            }
            if !CANCEL.load(Acquire) {
                let start = FRAME.load(Acquire);
                for (i, pair) in buf.chunks_exact_mut(2).enumerate() {
                    let v = (start + i).checked_sub(WARMUP).map(probe).unwrap_or(0.);
                    pair.fill((v * i32::MAX as f32) as i32);
                }
                FRAME.fetch_add(buf.len() / 2, Release);
                return true;
            }
        }
        false
    }
    pub fn apply(&mut self, buf: &mut [i32]) {
        let version = VERSION.load(Acquire);
        if version != self.version {
            if let Ok(g) = GAINS.try_lock() {
                self.eq = StereoEq::new(RATE as f32);
                self.eq.set_bands(&bands(*g), true);
                self.version = version;
            }
        }
        self.eq.process_interleaved(buf);
    }
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Saved {
    current: Curve,
    previous: Curve,
}

fn save(value: &Saved) -> std::io::Result<()> {
    let tmp = path().with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(value)?)?;
    std::fs::rename(tmp, path())?;
    *GAINS.lock().unwrap() = value.current;
    VERSION.fetch_add(1, Release);
    Ok(())
}

pub fn gains() -> encore_common::room::Curve {
    *GAINS.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn status() -> String {
    STATUS
        .get_or_init(|| Mutex::new("Ready".into()))
        .lock()
        .unwrap()
        .clone()
}

pub struct Controller {
    slot: Arc<MixerSlot>,
    hot: Arc<AtomicBool>,
    tx: broadcast::Sender<String>,
}
impl Controller {
    pub fn new(
        slot: Arc<MixerSlot>,
        hot: Arc<AtomicBool>,
        tx: broadcast::Sender<String>,
    ) -> Arc<Self> {
        let saved = load();
        *GAINS.lock().unwrap() = saved.current;
        Arc::new(Self { slot, hot, tx })
    }
    fn report(&self, msg: &str) {
        *STATUS
            .get_or_init(|| Mutex::new(String::new()))
            .lock()
            .unwrap() = msg.into();
        let _ = self.tx.send(
            serde_json::json!({"type":"RoomStatus","data":msg,"gains":*GAINS.lock().unwrap()})
                .to_string(),
        );
    }
    pub fn command(self: &Arc<Self>, cmd: &str) {
        if cmd == "status" {
            self.report(&status());
            return;
        }
        if active() {
            if cmd == "stop" {
                CANCEL.store(true, Release);
            }
            return;
        }
        if cmd == "undo" || cmd == "reset" {
            let old = load();
            let next = Saved {
                current: if cmd == "undo" { old.previous } else { [0; 9] },
                previous: old.current,
            };
            self.report(if save(&next).is_ok() {
                "Room correction updated"
            } else {
                "Could not save calibration"
            });
            return;
        }
        if cmd != "start" {
            return;
        }
        if MUTED.load(Acquire)
            || self.hot.load(Acquire)
            || !(1..=55).contains(&VOLUME.load(Acquire))
        {
            self.report("Unmute the microphones, let the speaker cool and set volume to 1–55%.");
            return;
        }
        *CAPTURE.lock().unwrap() = Vec::with_capacity(21000);
        CANCEL.store(false, Release);
        FRAME.store(0, Release);
        self.slot.set_active(true);
        ACTIVE.store(true, Release);
        let controller = self.clone();
        tokio::spawn(async move {
            let result =
                tokio::time::timeout(std::time::Duration::from_secs(24), controller.run()).await;
            controller.slot.set_active(false);
            ACTIVE.store(false, Release);
            *CAPTURE.lock().unwrap() = Vec::new();
            controller.report(match result {
                Ok(Ok(())) => "Calibrated · saved on speaker",
                Ok(Err(e)) => e,
                Err(_) => "Audio timed out. Try again.",
            });
        });
    }
    async fn wait(&self, target: usize) -> Result<(), &'static str> {
        loop {
            if CANCEL.load(Acquire) || self.hot.load(Acquire) {
                return Err("Stopped. Pause playback and leave the group before trying again.");
            }
            if FRAME.load(Acquire) >= target {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(12)).await;
        }
    }
    async fn run(&self) -> Result<(), &'static str> {
        self.report("Listening to the room…");
        self.wait(WARMUP - 2400).await?;
        let quiet = take();
        let mut data = [[0.; 2]; 18];
        for (i, row) in data.iter_mut().enumerate() {
            let hz = HZ[index(i)];
            self.report(&format!("Tone {} of 18 · {hz} Hz", i + 1));
            self.wait(WARMUP + (i + 1) * STEP - 2400).await?;
            *row = measure(&take(), &quiet, hz)?;
        }
        let current = correction(&data)?;
        self.wait(WARMUP + DURATION).await?;
        save(&Saved {
            current,
            previous: load().current,
        })
        .map_err(|_| "Could not save. Previous calibration retained.")
    }
}
fn take() -> Vec<[i16; 2]> {
    std::mem::replace(&mut *CAPTURE.lock().unwrap(), Vec::with_capacity(21000))
}
fn load() -> Saved {
    std::fs::read(path())
        .ok()
        .and_then(|v| serde_json::from_slice(&v).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn simulated_room_and_interruption() {
        let (tx, mut events) = broadcast::channel(32);
        let c = Controller::new(MixerSlot::new(), Arc::new(AtomicBool::new(false)), tx);
        let mut output = Output::new();
        volume(30);
        c.command("start");
        let mut buf = [0; 960];
        // Drive the real mixer and microphone paths in 10 ms blocks. Wait for
        // each progress event to keep the two simulated clocks in step.
        for step in 0..=18 {
            let _ = events.recv().await.unwrap();
            let frames = if step == 0 { WARMUP } else { STEP };
            for _ in 0..frames / 480 {
                assert!(output.render(&mut buf, false, false));
                if step == 4 || step == 15 {
                    for sample in &mut buf {
                        *sample *= 4;
                    }
                }
                capture(&buf);
            }
        }
        let _ = events.recv().await.unwrap();
        assert!(!active());
        assert_eq!(load().current, [0, 0, 0, -40, 0, 0, 0, 0, 0]);
        c.command("start");
        mute(true);
        assert!(!output.render(&mut buf, false, false));
        while active() {
            let _ = events.recv().await.unwrap();
        }
        assert_eq!(load().current[3], -40);
        mute(false);
        c.command("reset");
        assert_eq!(load().current, [0; 9]);
        c.command("undo");
        assert_eq!(load().current[3], -40);
        std::fs::remove_file(path()).unwrap();
    }
}
