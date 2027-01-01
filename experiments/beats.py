"""Independent check of beat timing, including the cost of the first call."""
import sys
import time

import librosa
import numpy as np


def measure(path):
    t = time.perf_counter()
    audio, rate = librosa.load(path, sr=22050, mono=True)
    tempo, beats = librosa.beat.beat_track(y=audio, sr=rate, hop_length=256, units='time')
    print(f'{time.perf_counter() - t:.3f}s | tempo {float(np.atleast_1d(tempo)[0]):.3f}'
          f' | beats {len(beats)}')
    if len(beats) > 1:
        slope, intercept = np.polyfit(np.arange(len(beats)), beats, 1)
        error = np.abs(beats - (intercept + slope * np.arange(len(beats))))
        print(f'Linear fit {60/slope:.3f} BPM | median/p95 deviation in ms'
              f' {1000 * np.percentile(error, [50, 95])}')


if __name__ == '__main__':
    for _ in range(2):
        measure(sys.argv[1])
