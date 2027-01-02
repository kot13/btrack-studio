use crate::{
    media::{Audio, Frame},
    project::*,
};
use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
};

#[derive(Clone, Copy, Default)]
pub struct Monitor {
    pub bus: usize,
    pub original: bool,
    pub solo: [bool; 6],
}

#[derive(Clone, Copy)]
pub struct RenderMix {
    mix: Mix,
    gains: [f32; 6],
    period: f64,
    monitor: Monitor,
}
impl RenderMix {
    pub fn new(mix: Mix, monitor: Monitor) -> Self {
        let gains = mix.channels.map(|c| {
            if c.muted {
                0.
            } else {
                10f32.powf(c.db as f32 / 20.)
            }
        });
        Self {
            mix,
            gains,
            period: RATE as f64 * 60. / mix.bpm,
            monitor,
        }
    }
    pub fn tick(&self, frame: usize) -> f32 {
        if self.gains[CLICK] == 0. || frame < self.mix.first {
            return 0.;
        }
        let offset = frame - self.mix.first;
        let beat = (offset as f64 / self.period).round();
        let t = offset as f64 - (beat * self.period).round();
        if !(0.0..560.).contains(&t) {
            return 0.;
        }
        let hz = if (beat as usize).is_multiple_of(self.mix.meter as usize) {
            1750.
        } else {
            1100.
        };
        let t = t as f32;
        (std::f32::consts::TAU * hz * t / RATE as f32).sin()
            * (-t / 90.).exp()
            * self.gains[CLICK]
            * 0.55
    }
    pub fn part(&self, a: &Audio, i: usize, n: usize) -> Frame {
        match i {
            SOURCE => self.scale_part(i, a.original[n]),
            CLICK => [self.tick(n); 2],
            _ => self.scale_part(i, [a.stems[n][2 * i], a.stems[n][2 * i + 1]]),
        }
    }
    pub fn scale_part(&self, i: usize, samples: Frame) -> Frame {
        samples.map(|x| x * self.gains[i])
    }
    pub fn sample(&self, a: &Audio, n: usize, levels: &mut [f32; 7]) -> Frame {
        let m = self.monitor;
        if m.original {
            return a.original[n];
        }
        let mut sum = [0.; 2];
        let solo = m.solo.contains(&true);
        let inputs: &[usize] = if a.stems.is_empty() {
            &[SOURCE, CLICK]
        } else {
            &[0, 1, 2, 3, CLICK]
        };
        for &i in inputs {
            let ch = self.mix.channels[i];
            let frame = self.part(a, i, n);
            levels[i] = levels[i].max(frame[0].abs()).max(frame[1].abs());
            let included = if solo {
                m.solo[i]
            } else {
                match m.bus {
                    0 => ch.line != 0,
                    4 => ch.phones,
                    _ => ch.line as usize == m.bus,
                }
            };
            if included {
                for j in 0..2 {
                    sum[j] += frame[j]
                }
            }
        }
        if m.bus != 0 && !solo {
            sum = sum.map(|x| x * 0.5)
        }
        levels[6] = levels[6].max(sum[0].abs()).max(sum[1].abs());
        sum
    }
}

struct Shared {
    mix: Mutex<RenderMix>,
    frame: AtomicUsize,
    seek: AtomicUsize,
    levels: [AtomicU32; 7],
    error: AtomicBool,
}
pub struct Player {
    _stream: cpal::Stream,
    shared: Arc<Shared>,
}
impl Player {
    pub fn start(audio: Arc<Audio>, mix: RenderMix, start: usize) -> Result<Self> {
        let device = cpal::default_host()
            .default_output_device()
            .context("Нет аудиовыхода")?;
        let config = device.default_output_config()?;
        let shared = Arc::new(Shared {
            mix: Mutex::new(mix),
            frame: AtomicUsize::new(start),
            seek: AtomicUsize::new(start),
            levels: Default::default(),
            error: AtomicBool::new(false),
        });
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => {
                stream::<f32>(device, config.into(), audio, shared.clone(), mix)?
            }
            cpal::SampleFormat::I16 => {
                stream::<i16>(device, config.into(), audio, shared.clone(), mix)?
            }
            cpal::SampleFormat::U16 => {
                stream::<u16>(device, config.into(), audio, shared.clone(), mix)?
            }
            x => bail!("Формат выхода {x:?} не поддержан"),
        };
        stream.play()?;
        Ok(Self {
            _stream: stream,
            shared,
        })
    }
    pub fn position(&self) -> usize {
        self.shared.frame.load(Ordering::Relaxed)
    }
    pub fn failed(&self) -> bool {
        self.shared.error.load(Ordering::Relaxed)
    }
    pub fn seek(&self, n: usize) {
        self.shared.seek.store(n, Ordering::Release)
    }
    pub fn mix(&self, mix: RenderMix) {
        *self.shared.mix.lock().unwrap() = mix
    }
    pub fn peaks(&self) -> [f32; 7] {
        self.shared
            .levels
            .each_ref()
            .map(|x| f32::from_bits(x.swap(0, Ordering::Relaxed)))
    }
}
fn stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: cpal::Device,
    config: cpal::StreamConfig,
    audio: Arc<Audio>,
    control: Arc<Shared>,
    mut mix: RenderMix,
) -> Result<cpal::Stream> {
    let error = control.clone();
    let channels = config.channels as usize;
    let increment = RATE as f64 / config.sample_rate as f64;
    let mut pos = 0.;
    let len = audio.original.len();
    Ok(device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            // One non-blocking snapshot per buffer, no allocations or disk I/O.
            if let Ok(value) = control.mix.try_lock() {
                mix = *value
            }
            let requested = control.seek.swap(usize::MAX, Ordering::AcqRel);
            if requested != usize::MAX {
                pos = requested as f64
            }
            let mut levels = [0.; 7];
            for frame in data.chunks_exact_mut(channels) {
                frame.fill(T::from_sample(0.));
                let n = pos as usize;
                if n >= len {
                    continue;
                }
                let mut sample = mix.sample(&audio, n, &mut levels);
                if pos.fract() > 0. && n + 1 < len {
                    let next = mix.sample(&audio, n + 1, &mut levels);
                    for j in 0..2 {
                        sample[j] += (next[j] - sample[j]) * pos.fract() as f32
                    }
                }
                if channels == 1 {
                    sample[0] = (sample[0] + sample[1]) * 0.5;
                }
                for (target, x) in frame.iter_mut().zip(sample) {
                    *target = T::from_sample(x.clamp(-1., 1.))
                }
                pos += increment;
            }
            for (p, v) in control.levels.iter().zip(levels) {
                p.fetch_max(v.to_bits(), Ordering::Relaxed);
            }
            control
                .frame
                .store((pos as usize).min(len), Ordering::Relaxed);
        },
        move |e| {
            if e.kind() != cpal::ErrorKind::Xrun {
                error.error.store(true, Ordering::Relaxed)
            }
        },
        None,
    )?)
}
