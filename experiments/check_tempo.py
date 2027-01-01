"""Measure the simple tempo estimator against synthetic pulses of known period."""
import numpy as np
from tempo import envelope, estimate, refine

rate = 44100
for target in (70, 90, 105, 120, 157, 180):
    signal = np.zeros(30 * rate, np.float32)
    indices = np.rint(np.arange(0.35, 29.95, 60 / target) * rate).astype(int)
    signal[indices] = 1
    flux, fps = envelope(signal, rate)
    actual = estimate(flux, fps)
    refined = refine(flux, fps, actual)
    print(target, actual, refined)
    assert actual and abs(actual - target) < 1, (target, actual)
    assert refined and abs(refined[0] - target) < 0.05
assert estimate(*envelope(np.zeros(10 * rate, np.float32), rate)) is None
