//! Microphone capture for dictated notes (desktop, via cpal).
//!
//! The audio stream lives on its own thread (cpal streams can't move between
//! threads on every platform); [`Recorder::stop`] ends it and returns the
//! recording as mono samples.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use crate::asr::{MAX_SECONDS, to_mono};

/// A finished recording.
pub struct Recording {
    pub sample_rate: u32,
    pub samples: Vec<f32>,
}

impl Recording {
    pub fn seconds(&self) -> f32 {
        self.samples.len() as f32 / self.sample_rate.max(1) as f32
    }
}

/// Reads a recorder's level from any thread.
#[derive(Clone)]
pub struct Meter(Arc<AtomicU32>);

impl Meter {
    pub fn level(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// A recording in progress.
pub struct Recorder {
    stop: mpsc::Sender<()>,
    thread: Option<JoinHandle<Result<Recording>>>,
    level: Arc<AtomicU32>,
}

impl Recorder {
    /// Starts recording from the default microphone. Fails if there is no
    /// microphone or the system refuses access.
    pub fn start() -> Result<Self> {
        let (stop, stopped) = mpsc::channel::<()>();
        let (ready, is_ready) = mpsc::channel::<Result<()>>();
        let level = Arc::new(AtomicU32::new(0));
        let meter = level.clone();
        let thread = std::thread::Builder::new()
            .name("paperradio-mic".into())
            .spawn(move || record(stopped, ready, meter))?;
        match is_ready.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self {
                stop,
                thread: Some(thread),
                level,
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => bail!("The microphone didn't start"),
        }
    }

    /// Loudness of the last moment of audio, 0.0–1.0, for a level meter.
    pub fn level(&self) -> f32 {
        self.meter().level()
    }

    /// A handle for reading the level from another thread.
    pub fn meter(&self) -> Meter {
        Meter(self.level.clone())
    }

    /// Stops and returns what was recorded.
    pub fn stop(mut self) -> Result<Recording> {
        let _ = self.stop.send(());
        self.thread
            .take()
            .ok_or_else(|| anyhow!("already stopped"))?
            .join()
            .map_err(|_| anyhow!("the recording thread crashed"))?
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Shared {
    channels: usize,
    max_frames: usize,
    buffer: std::sync::Mutex<Vec<f32>>,
    level: Arc<AtomicU32>,
}

fn record(
    stopped: mpsc::Receiver<()>,
    ready: mpsc::Sender<Result<()>>,
    level: Arc<AtomicU32>,
) -> Result<Recording> {
    let setup = || -> Result<(cpal::Stream, Arc<Shared>, u32)> {
        let device = cpal::default_host()
            .default_input_device()
            .context("No microphone found")?;
        let config = device
            .default_input_config()
            .context("The microphone can't be opened")?;
        let rate = config.sample_rate();
        let shared = Arc::new(Shared {
            channels: config.channels() as usize,
            max_frames: (MAX_SECONDS * rate as f32) as usize,
            buffer: std::sync::Mutex::new(Vec::new()),
            level,
        });
        let format = config.sample_format();
        let config: cpal::StreamConfig = config.into();
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, config, shared.clone()),
            SampleFormat::I16 => build::<i16>(&device, config, shared.clone()),
            SampleFormat::I32 => build::<i32>(&device, config, shared.clone()),
            SampleFormat::U16 => build::<u16>(&device, config, shared.clone()),
            other => bail!("Unsupported microphone format {other:?}"),
        }?;
        stream.play().context("The microphone didn't start")?;
        Ok((stream, shared, rate))
    };
    let (stream, shared, rate) = match setup() {
        Ok(v) => {
            let _ = ready.send(Ok(()));
            v
        }
        Err(e) => {
            let _ = ready.send(Err(anyhow!("{e:#}")));
            return Err(e);
        }
    };
    // Wait for stop (or the owner going away).
    let _ = stopped.recv();
    drop(stream);
    let interleaved = std::mem::take(&mut *shared.buffer.lock().unwrap());
    Ok(Recording {
        sample_rate: rate,
        samples: to_mono(&interleaved, shared.channels),
    })
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    shared: Arc<Shared>,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let on_error = |e| eprintln!("microphone: {e}");
    let stream = device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let mut peak = 0.0f32;
            let mut buffer = shared.buffer.lock().unwrap();
            let room = (shared.max_frames * shared.channels).saturating_sub(buffer.len());
            for &s in data.iter().take(room) {
                let v: f32 = s.to_sample();
                peak = peak.max(v.abs());
                buffer.push(v);
            }
            shared
                .level
                .store(peak.min(1.0).to_bits(), Ordering::Relaxed);
        },
        on_error,
        None,
    )?;
    Ok(stream)
}
