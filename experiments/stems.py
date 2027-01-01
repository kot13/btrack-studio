"""Small CPU benchmark for Deezer's 4stems v1.4.0 checkpoint and BT15B."""
import argparse
import json
import sys
import time
import wave
from pathlib import Path

import numpy as np

RATE, FFT, HOP, STEPS, BINS = 44100, 4096, 1024, 512, 1024
NAMES = ['Vocals', 'Drums', 'Bass', 'Other']
# Vocals muted. Drums, bass, other to LINE 1/2, 3/4, 5/6 and headphones.
ROUTES = [0, 0, 65, 130, 68, 136, 80, 160]


def model(tf, checkpoint):
    """Inference only, reading tensors directly. See Deezer's unet.py and 4stems.json."""
    reader = tf.train.load_checkpoint(str(checkpoint))

    def weight(kind, i, name):
        prefix = f'{kind}_{i}' if i else kind
        return tf.constant(reader.get_tensor(f'{prefix}/{name}'))

    def norm(x, i):
        params = [weight('batch_normalization', i, key)
                  for key in ('moving_mean', 'moving_variance', 'beta', 'gamma')]
        return tf.nn.batch_normalization(x, *params, variance_epsilon=0.001)

    def branch(x, n):
        skips = []
        for i in range(6):
            layer = 7 * n + i
            w = weight('conv2d', layer, 'kernel')
            x = tf.nn.conv2d(x, w, strides=2, padding='SAME')
            x = x + weight('conv2d', layer, 'bias')
            skips.append(x)
            if i < 5:
                x = tf.nn.elu(norm(x, 12 * n + i))
        for i in range(6):
            layer = 6 * n + i
            w = weight('conv2d_transpose', layer, 'kernel')
            shape = [1, x.shape[1] * 2, x.shape[2] * 2, w.shape[2]]
            x = tf.nn.conv2d_transpose(x, w, shape, strides=2, padding='SAME')
            x = tf.nn.elu(x + weight('conv2d_transpose', layer, 'bias'))
            x = norm(x, 12 * n + 6 + i)
            if i < 5:
                x = tf.concat([skips[4 - i], x], axis=-1)
        w = weight('conv2d', 7 * n + 6, 'kernel')
        x = tf.nn.conv2d(x, w, strides=1, padding='SAME', dilations=2)
        return tf.sigmoid(x + weight('conv2d', 7 * n + 6, 'bias'))

    @tf.function(autograph=False)
    def predict(magnitude):
        amplitudes = [branch(magnitude, n) * magnitude for n in range(4)]
        power = tf.square(tf.concat(amplitudes, axis=0)) + 2.5e-11
        return power / tf.reduce_sum(power, axis=0, keepdims=True)

    return predict


def separate(tf, predict, samples):
    """Stream blocks of 512 STFT frames and carry the overlap to the next block."""
    block = STEPS * HOP
    padded = np.pad(samples, ((FFT, block + FFT), (0, 0)))
    tail = np.zeros((FFT - HOP, 8), np.float32)
    for start in range(0, len(samples) + FFT, block):
        audio = padded[start:start + block + FFT - HOP]
        spectra = tf.signal.stft(audio.T, FFT, HOP)
        low = spectra[:, :, :BINS]
        magnitude = tf.transpose(tf.abs(low), [1, 2, 0])[None, ...]
        masks = tf.transpose(predict(magnitude), [0, 3, 1, 2])
        parts = tf.cast(masks, tf.complex64) * low
        parts = tf.pad(parts, [[0, 0], [0, 0], [0, 0], [0, FFT // 2 + 1 - BINS]])
        restored = tf.signal.inverse_stft(parts, FFT, HOP) * (2 / 3)
        rows = restored.numpy().reshape(8, -1).T
        rows[:len(tail)] += tail
        tail = rows[block:].copy()
        yield rows[max(0, FFT - start):min(block, len(samples) + FFT - start)]


def export(root, blocks, frames):
    if 44 + 16 * frames > 0xffffffff:
        raise ValueError('File exceeds BT15B RIFF limit')
    root.mkdir()  # Never merge into or overwrite a card.
    track = root / 'library' / '0001'
    track.mkdir(parents=True)
    (root / 'playlists').mkdir()
    count = 0
    peak = np.zeros(8)
    with wave.open(str(track / 'audio.wav'), 'wb') as out:
        out.setparams((8, 2, RATE, frames, 'NONE', 'not compressed'))
        for rows in blocks:
            if not np.isfinite(rows).all():
                raise ValueError('Non-finite samples')
            peak = np.maximum(peak, np.abs(rows).max(axis=0))
            # Fixed 6 dB headroom, preserve balance across all stems.
            pcm = np.rint(rows * 16384)
            if np.abs(pcm).max() > 32767:
                raise ValueError('Peak exceeds headroom')
            out.writeframesraw(pcm.astype('<i2').tobytes())
            count += len(rows)
    if count != frames:
        raise ValueError(f'Length mismatch: {count} vs {frames}')
    meta = dict(id='0001', title='Studio test', artist='', repeat=False,
                channels=[f'{name} {side}' for name in NAMES for side in 'LR'], routes=ROUTES)
    playlist = {'title': 'Studio', 'auto': False, 'tracks': ['0001']}
    for path, data in [(track / 'track.json', meta), (root / 'playlists' / 'test.json', playlist),
                       (root / 'settings.json', {'start': '0001'})]:
        path.write_text(json.dumps(data) + '\n', encoding='utf-8')
    print(f'{count} frames, channel peaks before attenuation {peak.round(4)}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('wav', type=Path)
    parser.add_argument('checkpoint', type=Path, help='Prefix ending in /model')
    parser.add_argument('output', type=Path, help='New, non-existent BTRACK folder')
    args = parser.parse_args()
    start = time.perf_counter()
    import tensorflow as tf
    tf.config.set_visible_devices([], 'GPU')
    with wave.open(str(args.wav), 'rb') as wav:
        if (wav.getframerate(), wav.getsampwidth(), wav.getnchannels()) != (RATE, 2, 2):
            raise ValueError('Expected PCM16 stereo at 44100 Hz')
        frames = wav.getnframes()
        data = np.frombuffer(wav.readframes(frames), '<i2')
        samples = data.reshape(frames, 2).astype(np.float32) / 32768
    predict = model(tf, args.checkpoint)
    print(f'Runtime, input and checkpoint opened in {time.perf_counter() - start:.3f}s')
    export(args.output, separate(tf, predict, samples), frames)
    duration = time.perf_counter() - start
    print(f'{frames / RATE:.3f}s audio in {duration:.3f}s, {frames / RATE / duration:.2f}x')
    if sys.platform == 'darwin':
        import resource
        peak = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
        print(f'Peak resident memory {peak / 2**20:.1f} MiB')


if __name__ == '__main__':
    main()
