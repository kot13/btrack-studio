//! Offline 44.1 kHz stereo separation. Inference uses channel-first tensors.
//! Each output frame contains L/R pairs for vocals, drums, bass and other.
use anyhow::{Context, Result, ensure};
use ort::{session::Session, value::TensorRef};
use realfft::{RealFftPlanner, num_complex::Complex32};
use std::{
    io::{Seek, Write},
    path::Path,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

const FFT: usize = 4096;
const HOP: usize = 1024;
const STEPS: usize = 512;
const BINS: usize = 1024;
const BLOCK: usize = STEPS * HOP;
const PLANE: usize = STEPS * BINS;
const INPUT: usize = 2 * PLANE;
pub const PCM_SCALE: f32 = 16384.;

#[derive(Default)]
pub struct Job {
    pub cancel: AtomicBool,
    pub percent: AtomicUsize,
}

impl Job {
    pub fn check(&self) -> Result<()> {
        ensure!(!self.cancel.load(Ordering::Relaxed), "Разделение отменено");
        Ok(())
    }
}

fn window() -> Vec<f32> {
    (0..FFT)
        .map(|k| 0.5 - 0.5 * (std::f32::consts::TAU * k as f32 / FFT as f32).cos())
        .collect()
}

// The reference model works on magnitudes and normalizes squared estimates
// across sources. The epsilon also gives four finite masks for a silent bin.
fn normalize(magnitude: &[f32], logits: &[f32], masks: &mut [f32]) {
    let len = magnitude.len();
    for (i, &m) in magnitude.iter().enumerate() {
        let power: [f32; 4] = std::array::from_fn(|s| {
            let v = logits[s * len + i] * m;
            v * v + 2.5e-11
        });
        let sum: f32 = power.iter().sum();
        for s in 0..4 {
            masks[s * len + i] = power[s] / sum;
        }
    }
}

pub fn separate(
    runtime: &Path,
    model: &Path,
    samples: &[[f32; 2]],
    job: &Job,
) -> Result<Vec<[f32; 8]>> {
    job.check()?;
    ensure!(!samples.is_empty(), "Пустая запись");
    ort::init_from(runtime)
        .context("Не удалось загрузить ONNX Runtime")?
        .commit();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let mut session = Session::builder()?
        .with_intra_threads(threads)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .with_intra_op_spinning(false)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .commit_from_file(model)
        .context("Не удалось открыть модель Spleeter")?;
    let mut planner = RealFftPlanner::<f32>::new();
    let forward = planner.plan_fft_forward(FFT);
    let inverse = planner.plan_fft_inverse(FFT);
    let mut analysis = forward.make_scratch_vec();
    let mut synthesis = inverse.make_scratch_vec();
    let mut time = forward.make_input_vec();
    let mut freq = forward.make_output_vec();
    let mut spectra = vec![Complex32::default(); INPUT];
    let mut magnitude = vec![0.; INPUT];
    let mut masks = vec![0.; 4 * INPUT];
    let mut result = vec![[0.; 8]; samples.len()];
    let window = window();
    let padded_len = samples.len() + FFT;
    // At 75% overlap the sum of squared periodic Hann windows is 3/2.
    let scale = (2. / 3.) / FFT as f32;
    for start in (0..padded_len).step_by(BLOCK) {
        job.check()?;
        for c in 0..2 {
            for step in 0..STEPS {
                let base = start + step * HOP;
                for k in 0..FFT {
                    let i = (base + k).wrapping_sub(FFT);
                    time[k] = samples.get(i).map_or(0., |s| s[c] * window[k]);
                }
                forward.process_with_scratch(&mut time, &mut freq, &mut analysis)?;
                let idx = c * PLANE + step * BINS;
                spectra[idx..idx + BINS].copy_from_slice(&freq[..BINS]);
                for i in 0..BINS {
                    magnitude[idx + i] = freq[i].norm();
                }
            }
        }
        job.check()?;
        let input = TensorRef::from_array_view(([1usize, 2, STEPS, BINS], magnitude.as_slice()))?;
        let outputs = session
            .run(ort::inputs![input])
            .context("Ошибка разделения в ONNX Runtime")?;
        let (shape, raw) = outputs[0].try_extract_tensor::<f32>()?;
        ensure!(
            **shape == [4, 2, STEPS as i64, BINS as i64],
            "Неверная форма выходного тензора Spleeter"
        );
        normalize(&magnitude, raw, &mut masks);
        // Accumulating into absolute sample positions carries the three
        // overlapping windows across block boundaries, including the last tail.
        for channel in 0..8 {
            job.check()?;
            for step in 0..STEPS {
                let base = start + step * HOP;
                if base >= padded_len {
                    break;
                }
                let idx = (channel % 2) * PLANE + step * BINS;
                let mask = channel * PLANE + step * BINS;
                for i in 0..BINS {
                    freq[i] = spectra[idx + i] * masks[mask + i];
                }
                freq[BINS..].fill(Complex32::default());
                inverse.process_with_scratch(&mut freq, &mut time, &mut synthesis)?;
                for k in FFT.saturating_sub(base)..FFT.min(padded_len - base) {
                    result[base + k - FFT][channel] += time[k] * window[k] * scale;
                }
            }
        }
        job.percent.store(
            ((start + BLOCK).min(padded_len) * 94) / padded_len,
            Ordering::Relaxed,
        );
    }
    Ok(result)
}

/// Quantize once so monitoring immediately after separation matches reopening
/// the project. Preserve the same 6 dB headroom as existing library files.
pub fn write_stems<W: Write + Seek>(target: W, stems: &mut [[f32; 8]], job: &Job) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 8,
        sample_rate: 44100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut wav = hound::WavWriter::new(target, spec)?;
    let len = stems.len();
    for (index, chunk) in stems.chunks_mut(8192).enumerate() {
        job.check()?;
        let mut writer = wav.get_i16_writer((chunk.len() * 8) as u32);
        for x in chunk.iter_mut().flatten() {
            let v = (*x * PCM_SCALE).round_ties_even();
            ensure!(v.abs() <= 32767., "Недопустимый уровень сигнала стемов");
            writer.write_sample(v as i16);
            *x = v / PCM_SCALE;
        }
        writer.flush()?;
        job.percent
            .store(94 + index * 8192 * 5 / len, Ordering::Relaxed);
    }
    wav.finalize()?;
    job.check()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zero_bins_and_source_ratios() {
        let mut m = [0.; 8];
        normalize(&[0., 2.], &[0., 0.5, 0., 1., 0., 0., 0., 0.], &mut m);
        assert!(m.iter().step_by(2).all(|v| *v == 0.25));
        assert_eq!((m[1], m[3]), (0.2, 0.8));
    }
    #[test]
    fn overlap_is_unity() {
        let w = window();
        for i in 0..HOP {
            let sum = (0..4).map(|n| w[i + n * HOP].powi(2)).sum::<f32>();
            assert!((sum * 2. / 3. - 1.).abs() < 1e-6);
        }
    }
}
