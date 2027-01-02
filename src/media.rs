use crate::progress::Progress;
use crate::project::*;
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};
use symphonia::core::{audio::SampleBuffer, errors::Error, io::MediaSourceStream, probe::Hint};

pub type Frame = [f32; 2];

/// Only called after the library no longer references this working copy.
pub fn discard_copy(dir: &Path) -> Result<()> {
    if !dir.try_exists()? {
        return Ok(());
    }
    ensure!(
        !dir.is_symlink() && dir.is_dir(),
        "Необычный путь к рабочей копии"
    );
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        ensure!(
            matches!(
                entry.file_name().to_str(),
                Some("mix.wav" | "stems.wav" | ".DS_Store")
            ) && entry.file_type()?.is_file(),
            "В папке есть другие файлы"
        );
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSFileManager, NSURL};
        let url = NSURL::from_directory_path(dir).context("Неверный путь к рабочей копии")?;
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, None)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let trash = tempfile::Builder::new()
            .prefix(".deleted-")
            .tempdir_in(dir.parent().unwrap())?;
        fs::rename(dir, trash.path().join(dir.file_name().unwrap()))?;
        trash.keep();
    }
    Ok(())
}

pub struct Audio {
    pub original: Arc<Vec<Frame>>,
    pub stems: Vec<[f32; 8]>,
    pub peaks: [Arc<Vec<f32>>; 6],
}
impl Audio {
    pub fn new(original: impl Into<Arc<Vec<Frame>>>, stems: Vec<[f32; 8]>) -> Self {
        let original = original.into();
        let mut peaks: [Vec<f32>; 6] = Default::default();
        for block in original.chunks(256) {
            peaks[SOURCE].push(
                block
                    .iter()
                    .fold(0f32, |a, [l, r]| a.max(l.abs()).max(r.abs())),
            );
        }
        for block in stems.chunks(256) {
            let mut high = [0f32; 4];
            for frame in block {
                for i in 0..4 {
                    high[i] = high[i].max(frame[2 * i].abs()).max(frame[2 * i + 1].abs());
                }
            }
            for i in 0..4 {
                peaks[i].push(high[i])
            }
        }
        Self {
            original,
            stems,
            peaks: peaks.map(Arc::new),
        }
    }
    #[cfg(test)]
    pub fn load(root: &Path, song: &Song) -> Result<Self> {
        Self::load_with_progress(root, song, &Progress::default())
    }
    pub fn load_with_progress(root: &Path, song: &Song, progress: &Progress) -> Result<Self> {
        let dir = song.path(root);
        progress.stage("Читаю оригинал");
        let original = read_wav::<2>(&dir.join("mix.wav"), song.frames, 32768., progress)?;
        let stems = if song.stems {
            progress.stage("Читаю стемы");
            read_wav::<8>(
                &dir.join("stems.wav"),
                song.frames,
                btrack_stems::PCM_SCALE,
                progress,
            )?
        } else {
            vec![]
        };
        progress.stage("Строю волновую форму");
        Ok(Self::new(original, stems))
    }
}

fn read_wav<const N: usize>(
    path: &Path,
    frames: usize,
    denom: f32,
    progress: &Progress,
) -> Result<Vec<[f32; N]>> {
    let r = hound::WavReader::open(path).with_context(|| format!("Файл {}", path.display()))?;
    ensure!(
        r.spec() == spec(N as u16) && r.duration() as usize == frames,
        "Несовместимый WAV или длина"
    );
    // The library always stores little-endian PCM16. Keep hound's buffered
    // reader at the start of the data chunk, but decode whole blocks at once.
    let mut reader = r.into_inner();
    let mut result = vec![[0.; N]; frames];
    let mut buf = vec![0u8; 128 * 1024];
    let mut done = 0;
    for block in result.as_flattened_mut().chunks_mut(buf.len() / 2) {
        let bytes = &mut buf[..block.len() * 2];
        reader
            .read_exact(bytes)
            .with_context(|| format!("Чтение {}", path.display()))?;
        for (dest, sample) in block.iter_mut().zip(bytes.as_chunks::<2>().0) {
            *dest = i16::from_le_bytes(*sample) as f32 / denom;
        }
        done += block.len();
        progress.advance(done, frames * N);
    }
    Ok(result)
}
pub fn spec(channels: u16) -> hound::WavSpec {
    hound::WavSpec {
        channels,
        sample_rate: RATE as u32,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    }
}
pub fn pcm(sample: f32) -> i16 {
    (sample * 32768.).round() as i16
}

fn decode(path: &Path, progress: &Progress) -> Result<Vec<Frame>> {
    let stream = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|v| v.to_str()) {
        hint.with_extension(ext);
    }
    let mut file = symphonia::default::get_probe()
        .format(&hint, stream, &Default::default(), &Default::default())?
        .format;
    let track = file.default_track().context("Нет звуковой дорожки")?;
    let mut decoder =
        symphonia::default::get_codecs().make(&track.codec_params, &Default::default())?;
    let id = track.id;
    let total = track.codec_params.n_frames.unwrap_or(0) as usize;
    let mut frames = Vec::new();
    let mut rate = 0;
    loop {
        let packet = match file.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.into()),
        };
        if packet.track_id() != id {
            continue;
        }
        let audio = decoder.decode(&packet)?;
        let spec = *audio.spec();
        let n = spec.channels.count();
        ensure!(
            (n == 1 || n == 2)
                && matches!(spec.rate, 44100 | 48000)
                && (rate == 0 || rate == spec.rate),
            "Нужен WAV или MP3, моно/стерео, 44,1 или 48 кГц"
        );
        rate = spec.rate;
        let mut buf = SampleBuffer::<f32>::new(audio.capacity() as _, spec);
        buf.copy_interleaved_ref(audio);
        frames.extend(buf.samples().chunks_exact(n).map(|p| [p[0], p[n - 1]]));
        progress.advance(frames.len(), total);
        ensure!(
            frames.len() <= rate as usize * 60 * 20,
            "Лимит этой сборки — 20 минут на песню"
        );
    }
    ensure!(!frames.is_empty(), "Пустой файл");
    if rate as usize == RATE {
        return Ok(frames);
    }
    let count = (frames.len() * RATE + rate as usize / 2) / rate as usize;
    Ok((0..count)
        .map(|j| interpolate(&frames, j as f64 * rate as f64 / RATE as f64))
        .collect())
}
pub fn interpolate(input: &[Frame], position: f64) -> Frame {
    let i = (position as usize).min(input.len() - 1);
    let a = input[i];
    let b = input[(i + 1).min(input.len() - 1)];
    std::array::from_fn(|c| a[c] + (b[c] - a[c]) * position.fract() as f32)
}
pub fn import(
    root: &Path,
    path: &Path,
    mut id: usize,
    progress: &Progress,
) -> Result<(Song, Audio)> {
    progress.stage("Читаю аудиофайл");
    let mut original = decode(path, progress)?;
    progress.stage("Сохраняю рабочую копию");
    let mut song = Song {
        id,
        title: title(path),
        frames: original.len(),
        stems: false,
        mix: Mix::default(),
    };
    while song.path(root).try_exists()? {
        id += 1;
        song.id = id
    }
    let dir = tempfile::tempdir_in(root)?;
    let mut w = hound::WavWriter::create(dir.path().join("mix.wav"), spec(2))?;
    for (i, f) in original.iter_mut().flatten().enumerate() {
        if i % 16384 == 0 {
            progress.advance(i / 2, song.frames);
        }
        let v = pcm(*f);
        w.write_sample(v)?;
        *f = v as f32 / 32768.;
    }
    w.finalize()?;
    progress.stage("Определяю темп");
    if let Some(bpm) = crate::tempo::estimate(&original, progress) {
        song.mix.bpm = bpm
    }
    progress.stage("Строю волновую форму");
    let audio = Audio::new(original, vec![]);
    fs::rename(dir.path(), song.path(root))?;
    Ok((song, audio))
}

pub use btrack_stems::Job;

fn engine_paths() -> Result<(PathBuf, PathBuf)> {
    let exe = std::env::current_exe()?;
    let parent = exe
        .parent()
        .context("Не удалось определить путь к приложению")?;
    let (library, model) = if parent.ends_with("Contents/MacOS") {
        let contents = parent.parent().unwrap();
        (
            contents.join("Frameworks/libonnxruntime.dylib"),
            contents.join("Resources/4stems.onnx"),
        )
    } else {
        // Avoid embedding the builder's absolute project path in release binaries.
        #[cfg(debug_assertions)]
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".models");
        #[cfg(not(debug_assertions))]
        let root = std::env::current_dir()?.join(".models");
        let lib = if cfg!(target_os = "macos") {
            "libonnxruntime.1.24.2.dylib"
        } else if cfg!(windows) {
            "onnxruntime.dll"
        } else {
            "libonnxruntime.so"
        };
        (root.join("runtime/lib").join(lib), root.join("4stems.onnx"))
    };
    ensure!(
        library.is_file() && model.is_file(),
        "Нет ONNX Runtime или модели 4stems. Переустановите BTrack Studio или выполните sh scripts/setup-model.sh для сборки из исходников."
    );
    Ok((library, model))
}

pub fn separate(root: &Path, song: &Song, source: &Audio, job: &Job) -> Result<Audio> {
    job.check()?;
    ensure!(
        song.frames == source.original.len(),
        "Длина записи изменилась"
    );
    let (runtime, model) = engine_paths()?;
    let mut stems = btrack_stems::separate(&runtime, &model, &source.original, job)?;
    let dir = song.path(root);
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    btrack_stems::write_stems(tmp.as_file_mut(), &mut stems, job)?;
    tmp.as_file().sync_all()?;
    let audio = Audio::new(source.original.clone(), stems);
    job.check()?;
    tmp.persist(dir.join("stems.wav"))
        .context("Сохранение стемов")?;
    job.percent.store(100, std::sync::atomic::Ordering::Relaxed);
    Ok(audio)
}
