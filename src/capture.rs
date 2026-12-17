//! Microphone capture: Core Audio via cpal. The audio callback only mixes to mono, tracks the level and hands
//! the buffer to a worker thread, which resamples and FLAC-encodes (straight into the history file) as the
//! recording runs. The input unit exists only while recording; stopping drops it, which also clears the
//! system's microphone indicator.
//!
//! Profiling hook: in a `VERBATIM_INSTANCE` build, `VERBATIM_SIMULATE_MIC=<audio file>` replaces the microphone
//! with that file, looped, fed at `VERBATIM_SIMULATE_SPEED`× real time (default 1). Everything after the
//! audio callback is the production path.

use crate::audio::{Encoded, Encoder};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

enum Input {
    Mic(cpal::Stream),
    Simulated {
        stop: Arc<AtomicBool>,
        feeder: JoinHandle<()>,
    },
}

pub struct Recorder {
    input: Input,
    tx: mpsc::Sender<Option<Vec<f32>>>,
    worker: JoinHandle<Encoded>,
}

/// Input level for the HUD: the last callback's peak, as f32 bits. Negative until the first audio arrives
/// (USB and Bluetooth microphones can take a second or two to start).
pub type Level = Arc<AtomicU32>;

pub fn read_level(level: &Level) -> f32 {
    f32::from_bits(level.load(Ordering::Relaxed))
}

fn spawn_encoder(
    rate: u32,
    file: Option<std::fs::File>,
    rx: mpsc::Receiver<Option<Vec<f32>>>,
) -> Result<JoinHandle<Encoded>, String> {
    std::thread::Builder::new()
        .name("encode".into())
        .spawn(move || {
            let mut enc = Encoder::new(rate, file);
            // `None` (or a dropped sender) ends the take.
            while let Ok(Some(buf)) = rx.recv() {
                enc.push(&buf);
            }
            enc.finish()
        })
        .map_err(|e| e.to_string())
}

impl Recorder {
    /// Starts the default microphone. With `file`, FLAC frames are appended to it as they are encoded.
    pub fn start(level: Level, file: Option<std::fs::File>) -> Result<Self, String> {
        level.store((-1f32).to_bits(), Ordering::Relaxed);
        if !crate::config::instance().is_empty() {
            if let Ok(path) = std::env::var(crate::product::SIMULATE_MIC_ENV) {
                return Self::simulate(level, file, path.into());
            }
        }
        let host = cpal::default_host();
        let device = host.default_input_device().ok_or("No microphone found.")?;
        let supported = device
            .default_input_config()
            .map_err(|e| format!("Microphone unavailable: {e}"))?;
        let cfg = supported.config();
        let channels = cfg.channels as usize;
        let (tx, rx) = mpsc::channel::<Option<Vec<f32>>>();
        let worker = spawn_encoder(cfg.sample_rate, file, rx)?;
        let err = |e: cpal::Error| eprintln!("audio stream error: {e}");
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => {
                let (tx, level) = (tx.clone(), level.clone());
                device.build_input_stream::<f32, _, _>(
                    cfg,
                    move |d, _| deliver(d.iter().copied(), channels, &tx, &level),
                    err,
                    None,
                )
            }
            cpal::SampleFormat::I16 => {
                let (tx, level) = (tx.clone(), level.clone());
                device.build_input_stream::<i16, _, _>(
                    cfg,
                    move |d, _| {
                        deliver(d.iter().map(|s| *s as f32 / 32768.0), channels, &tx, &level)
                    },
                    err,
                    None,
                )
            }
            cpal::SampleFormat::I32 => {
                let (tx, level) = (tx.clone(), level.clone());
                device.build_input_stream::<i32, _, _>(
                    cfg,
                    move |d, _| {
                        deliver(
                            d.iter().map(|s| *s as f32 / 2_147_483_648.0),
                            channels,
                            &tx,
                            &level,
                        )
                    },
                    err,
                    None,
                )
            }
            f => return Err(format!("Unsupported microphone sample format {f:?}.")),
        }
        .map_err(|e| format!("Cannot open the microphone: {e}"))?;
        stream
            .play()
            .map_err(|e| format!("Cannot start the microphone: {e}"))?;
        Ok(Self {
            input: Input::Mic(stream),
            tx,
            worker,
        })
    }

    fn simulate(
        level: Level,
        file: Option<std::fs::File>,
        path: std::path::PathBuf,
    ) -> Result<Self, String> {
        let speed: f64 = std::env::var(crate::product::SIMULATE_SPEED_ENV)
            .ok()
            .and_then(|s| s.parse().ok())
            .filter(|s: &f64| *s > 0.0)
            .unwrap_or(1.0);
        let mut rate = 0;
        crate::audio::decode_file(&path, |_, r| {
            rate = r;
            false
        })?;
        let (tx, rx) = mpsc::channel::<Option<Vec<f32>>>();
        let worker = spawn_encoder(rate, file, rx)?;
        let stop = Arc::new(AtomicBool::new(false));
        let (stop2, tx2) = (stop.clone(), tx.clone());
        let feeder = std::thread::spawn(move || {
            let t0 = std::time::Instant::now();
            let mut fed = 0f64;
            while !stop2.load(Ordering::Relaxed) {
                let r = crate::audio::decode_file(&path, |mono, rate| {
                    deliver(mono.iter().copied(), 1, &tx2, &level);
                    fed += mono.len() as f64 / rate as f64 / speed;
                    let ahead = fed - t0.elapsed().as_secs_f64();
                    if ahead > 0.0 {
                        std::thread::sleep(std::time::Duration::from_secs_f64(ahead));
                    }
                    !stop2.load(Ordering::Relaxed)
                });
                if r.is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            input: Input::Simulated { stop, feeder },
            tx,
            worker,
        })
    }

    /// Closes the microphone (call on the thread that started it); join the handle for the encoded take.
    pub fn stop(self) -> JoinHandle<Encoded> {
        match self.input {
            Input::Mic(stream) => drop(stream),
            Input::Simulated { stop, feeder } => {
                stop.store(true, Ordering::Relaxed);
                let _ = feeder.join();
            }
        }
        let _ = self.tx.send(None);
        self.worker
    }
}

fn deliver(
    samples: impl Iterator<Item = f32>,
    channels: usize,
    tx: &mpsc::Sender<Option<Vec<f32>>>,
    level: &AtomicU32,
) {
    let mut mono = Vec::with_capacity(1024);
    let mut acc = 0.0;
    let mut peak = 0f32;
    for (i, s) in samples.enumerate() {
        acc += s;
        if (i + 1) % channels == 0 {
            let m = acc / channels as f32;
            peak = peak.max(m.abs());
            mono.push(m);
            acc = 0.0;
        }
    }
    level.store(peak.to_bits(), Ordering::Relaxed);
    let _ = tx.send(Some(mono));
}
