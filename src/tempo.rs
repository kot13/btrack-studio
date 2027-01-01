use crate::{media::Frame, project::RATE};
use rustfft::{FftPlanner, num_complex::Complex32};

const HOP: usize = 220;
const N: usize = 1024;
const FPS: f64 = RATE as f64 / HOP as f64;

// Positive spectral changes are robust to long held notes.
pub fn estimate(input: &[Frame], progress: &crate::progress::Progress) -> Option<f64> {
    if input.len() < 10 * RATE {
        return None;
    }
    let mut planner = FftPlanner::new();
    let fft = planner.plan_fft_forward(N);
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let win: Vec<_> = (0..N)
        .map(|i| 0.25 * (1. - (std::f32::consts::TAU * i as f32 / N as f32).cos()))
        .collect();
    let mut prev = [0f32; N / 2];
    let mut data = [Complex32::default(); N];
    let mut flux = Vec::new();
    for (j, samples) in input.windows(N).step_by(HOP).enumerate() {
        if j % 128 == 0 {
            progress.advance(j * HOP, input.len());
        }
        for (i, p) in samples.iter().enumerate() {
            data[i] = Complex32::new((p[0] + p[1]) * win[i], 0.)
        }
        fft.process_with_scratch(&mut data, &mut scratch);
        let mut sum = 0.;
        for (k, last) in prev.iter_mut().enumerate() {
            let x = (1. + 10. * data[k].norm()).ln();
            sum += (x - *last).max(0.);
            *last = x;
        }
        flux.push(sum)
    }
    let mean = flux.iter().sum::<f32>() / flux.len() as f32;
    let size = (flux.len() * 2).next_power_of_two();
    let mut ac = vec![Complex32::default(); size];
    for (x, y) in ac.iter_mut().zip(&flux) {
        x.re = y - mean
    }
    planner.plan_fft_forward(size).process(&mut ac);
    for z in &mut ac {
        *z = Complex32::new(z.norm_sqr(), 0.)
    }
    planner.plan_fft_inverse(size).process(&mut ac);
    if ac[0].re <= 1e-6 {
        return None;
    }
    let mut best = 0.1;
    let mut bpm = None;
    for n in 1200..=4000 {
        let b = n as f64 / 20.;
        let score = (1..=4)
            .map(|k| {
                let p = k as f64 * FPS * 60. / b;
                let i = p as usize;
                let val = ac[i].re + (ac[i + 1].re - ac[i].re) * p.fract() as f32;
                (val / ac[0].re) as f64 / k as f64
            })
            .sum::<f64>()
            * (-0.15 * (b / 115.).log2().powi(2)).exp();
        if score > best {
            best = score;
            bpm = Some(b)
        }
    }
    let bpm = bpm?;
    // Locate a coherent pulse or subdivision near the coarse period.
    let size = (flux.len() * 8).next_power_of_two();
    let mut spectrum = vec![Complex32::default(); size];
    for (i, &sample) in flux.iter().enumerate() {
        spectrum[i].re =
            (sample - mean) * (1. - (std::f32::consts::TAU * i as f32 / flux.len() as f32).cos());
    }
    planner.plan_fft_forward(size).process(&mut spectrum);
    let mut refined = bpm;
    let mut threshold = 0.05 * mean * flux.len() as f32;
    for multiple in 1..=4 {
        let scale = size as f64 * multiple as f64 / (60. * FPS);
        for j in ((bpm - 1.) * scale) as usize..=((bpm + 1.) * scale) as usize {
            let (l, c, r) = (
                spectrum[j - 1].norm(),
                spectrum[j].norm(),
                spectrum[j + 1].norm(),
            );
            if c > threshold && c > l && c > r {
                threshold = c;
                refined = (j as f64 + 0.5 * ((r - l) / (2. * c - l - r)) as f64) / scale;
            }
        }
    }
    Some((refined * 100.).round() / 100.)
}
