//! Снимок экспорта живёт в рабочем потоке до закрытия окна или DONE.
use super::{Error, Job, Result, protocol::GROUP};
use crate::{Library, Progress, export, media};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek},
    path::{Path, PathBuf},
};

// Порядок полей — json.dumps(sort_keys=True, ensure_ascii=False, separators=(",", ":")).
// Структуры также исключают посторонние поля из ключа и передачи.
#[derive(Clone, Deserialize, Serialize)]
pub struct Track {
    #[serde(default)]
    artist: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    channels: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    repeat: bool,
    routes: Vec<u8>,
    pub title: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct List {
    #[serde(default)]
    auto: bool,
    pub title: String,
    pub tracks: Vec<String>,
}

pub struct SongFile {
    pub track: Track,
    pub key: String,
    pub path: PathBuf,
    pub size: usize,
    pub crc: u32,
}

pub struct Manifest {
    _dir: tempfile::TempDir,
    pub songs: Vec<SongFile>,
    pub list: Option<List>,
    pub warnings: Vec<String>,
}

pub fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(value).map_err(|_| Error::Invalid("JSON"))?;
    if bytes.len() > 8192 {
        return Err(Error::Invalid("JSON"));
    }
    Ok(bytes)
}

fn metadata<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let mut bytes = vec![];
    File::open(path)?.take(8193).read_to_end(&mut bytes)?;
    if bytes.len() > 8192 {
        return Err(Error::Invalid("JSON"));
    }
    serde_json::from_slice(&bytes).map_err(|_| Error::Invalid("JSON"))
}

fn name(s: &str, max: usize) -> bool {
    s.len() <= max && !s.bytes().any(|b| b < 32)
}

fn key(digest: Sha256) -> String {
    format!("{:x}", digest.finalize())[..32].to_owned()
}

pub fn playlist_key(bytes: &[u8]) -> String {
    key(Sha256::new().chain_update(b"P\0").chain_update(bytes))
}

impl Manifest {
    pub fn prepare(
        root: &Path,
        library: &Library,
        set: bool,
        progress: &Progress,
        job: &Job,
    ) -> Result<Self> {
        let temp = tempfile::Builder::new().prefix("btrack-usb-").tempdir()?;
        let report = export::card(temp.path(), root, library, set, progress)
            .map_err(|e| Error::Upload(format!("Не удалось подготовить экспорт. {e:#}")))?;
        job.check()?;
        let mut manifest = Self::read(temp, set, progress, job)?;
        manifest.warnings = report.warnings;
        Ok(manifest)
    }

    pub fn read(dir: tempfile::TempDir, set: bool, progress: &Progress, job: &Job) -> Result<Self> {
        let tree = dir.path().join("BTRACK");
        let list = if set {
            let list: List = metadata(&tree.join("playlists/live.json"))?;
            if !name(&list.title, 80)
                || list.title.is_empty()
                || !(1..=128).contains(&list.tracks.len())
            {
                return Err(Error::Invalid("JSON"));
            }
            Some(list)
        } else {
            None
        };
        let mut songs = vec![];
        let mut occurrences = HashMap::new();
        let mut buf = vec![0; GROUP];
        let single = ["0001".to_string()];
        let order = list.as_ref().map_or(single.as_slice(), |p| &p.tracks);
        let mut seen = std::collections::HashSet::new();
        for source in order {
            if !seen.insert(source) {
                continue;
            }
            job.check()?;
            if source.len() != 4 || !source.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Error::Invalid("JSON"));
            }
            let folder = tree.join("library").join(source);
            let path = folder.join("audio.wav");
            let mut wav = File::open(&path)?;
            let size = wav.metadata()?.len() as usize;
            if size > 1 << 30 {
                return Err(Error::Invalid("LIMIT"));
            }
            let mut header = [0; 12];
            if wav.read_exact(&mut header).is_err()
                || &header[..4] != b"RIFF"
                || &header[8..] != b"WAVE"
                || u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize + 8 != size
            {
                return Err(Error::Invalid("WAV"));
            }
            wav.rewind()?;
            let reader = hound::WavReader::new(&mut wav).map_err(|_| Error::Invalid("WAV"))?;
            let channels = reader.spec().channels;
            let samples = reader.len() as usize;
            if !(1..=16).contains(&channels)
                || reader.spec() != media::spec(channels)
                || reader.duration() == 0
                || reader.into_inner().stream_position()? as usize + 2 * samples != size
            {
                return Err(Error::Invalid("WAV"));
            }
            wav.rewind()?;
            let mut track: Track = metadata(&folder.join("track.json"))?;
            if track.id.as_ref() != Some(source)
                || track.title.is_empty()
                || !name(&track.title, 80)
                || !name(&track.artist, 64)
                || track.routes.len() != channels as usize
                || track.channels.as_ref().is_some_and(|labels| {
                    labels.len() != channels as usize || labels.iter().any(|s| !name(s, 8192))
                })
            {
                return Err(Error::Invalid("JSON"));
            }
            progress.stage(format!("Проверяю WAV · {}", track.title));
            track.id = None;
            let mut sha = Sha256::new()
                .chain_update(b"T\0")
                .chain_update(encode(&track)?)
                .chain_update([0]);
            let mut crc = crc32fast::Hasher::new();
            for offset in (0..size).step_by(GROUP) {
                job.check()?;
                let data = &mut buf[..GROUP.min(size - offset)];
                wav.read_exact(data)?;
                sha.update(&*data);
                crc.update(data);
                progress.advance(offset + data.len(), size);
            }
            let ordinal = occurrences.entry(sha.clone().finalize()).or_insert(0u8);
            sha.update([*ordinal]);
            *ordinal += 1;
            track.id = Some(source.clone());
            songs.push(SongFile {
                track,
                key: key(sha),
                path,
                size,
                crc: crc.finalize(),
            });
        }
        Ok(Self {
            _dir: dir,
            songs,
            list,
            warnings: vec![],
        })
    }
}
