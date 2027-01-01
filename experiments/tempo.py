"""Offline baseline for steady tempo. Only NumPy and uncompressed PCM16 WAV."""
import argparse
import time
import wave
from pathlib import Path

import numpy as np


def envelope(samples, rate):
    # Positive spectral changes in short, overlapping windows, at ~200 Hz.
    hop = round(rate / 200)
    size = 1024
    window = np.hanning(size).astype(np.float32)
    frames = np.lib.stride_tricks.sliding_window_view(samples, size)[::hop]
    previous = np.zeros(size // 2 + 1, np.float32)
    result = []
    for start in range(0, len(frames), 512):
        spectrum = np.abs(np.fft.rfft(frames[start:start + 512] * window))
        logged = np.log1p(spectrum * 10)
        delta = np.diff(logged, axis=0, prepend=previous[None, :])
        result.append(np.maximum(delta, 0).mean(axis=1))
        previous = logged[-1]
    return np.concatenate(result), rate / hop


def estimate(flux, fps):
    centered = flux - np.mean(flux)
    power = np.abs(np.fft.rfft(centered, n=2 * len(flux))) ** 2
    ac = np.fft.irfft(power)
    if ac[0] < 1e-8:
        return None
    ac /= ac[0]
    # Score the pulse and its first few multiples. Slightly prefer common tempos.
    bpm = np.arange(60, 201, 0.05)
    period = 60 * fps / bpm
    score = sum(np.interp(k * period, np.arange(len(ac)), ac) / k
                for k in range(1, 5))
    score *= np.exp(-0.15 * np.log2(bpm / 115) ** 2)
    if score.max() < 0.1:
        return None
    return round(float(bpm[np.argmax(score)]), 2)


def refine(flux, fps, bpm):
    """Find a phase-coherent pulse or subdivision near the initial estimate."""
    if bpm is None:
        return None
    size = 8 * len(flux)
    window = np.hanning(len(flux))
    spectrum = np.abs(np.fft.rfft(window * (flux - flux.mean()), n=size))
    best = None
    for multiple in (1, 2, 3, 4):
        scale = size * multiple / (fps * 60)
        lo, hi = round((bpm - 1) * scale), round((bpm + 1) * scale)
        index = lo + int(spectrum[lo:hi + 1].argmax())
        left, mid, right = spectrum[index - 1:index + 2]
        if mid <= max(left, right) or mid < 0.05 * np.dot(window, flux):
            continue
        peak = index + 0.5 * (right - left) / (2 * mid - left - right)
        if best is None or mid > best[0]:
            best = (mid, round(float(peak / scale), 3), multiple)
    return best[1:] if best else None


def analyze(path):
    with wave.open(str(path), 'rb') as wav:
        if wav.getsampwidth() != 2 or wav.getnchannels() > 2:
            raise ValueError('Expected PCM16 mono or stereo')
        rate = wav.getframerate()
        if wav.getnframes() < 10 * rate:
            raise ValueError('Use at least 10 seconds')
        data = np.frombuffer(wav.readframes(wav.getnframes()), '<i2')
        samples = data.reshape(-1, wav.getnchannels()).mean(axis=1, dtype=np.float32) / 32768
    flux, fps = envelope(samples, rate)
    width = round(30 * fps)
    windows = [estimate(flux[k:k + width], fps)
               for k in range(0, len(flux) - width + 1, width)]
    bpm = estimate(flux, fps)
    return bpm, refine(flux, fps, bpm), windows


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('wav', type=Path)
    args = parser.parse_args()
    for _ in range(2):
        t = time.perf_counter()
        bpm, refined, segments = analyze(args.wav)
        print(f'{time.perf_counter()-t:.3f}s | BPM {bpm} | refined (BPM, multiple) {refined}'
              f' | 30s windows {segments}')
