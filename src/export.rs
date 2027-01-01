use crate::{
    audio::{Monitor, RenderMix},
    media::{Audio, pcm, spec},
    project::*,
};
use anyhow::{Context, Result, ensure};
use hound::WavWriter;
use serde_json::json;
use std::{collections::BTreeMap, fs, path::Path};

use crate::progress::Progress;

#[derive(Default, Debug)]
pub struct Report {
    pub warnings: Vec<String>,
}

#[derive(Default, Clone, Copy)]
struct Peak {
    amplitude: f32,
    frame: usize,
    name: &'static str,
}

impl Peak {
    fn observe(&mut self, x: f32, frame: usize, name: &'static str) -> Result<()> {
        ensure!(x.is_finite(), "Некорректный сигнал в канале «{name}»");
        if x.abs() > self.amplitude {
            *self = Self {
                amplitude: x.abs(),
                frame,
                name,
            };
        }
        Ok(())
    }

    fn gain(self) -> f32 {
        if self.amplitude > 1. {
            0.999 / self.amplitude
        } else {
            1.
        }
    }

    fn protect(self, song: &Song, report: &mut Report) -> f32 {
        let gain = self.gain();
        if gain < 1. {
            report.warnings.push(format!(
                "«{}» · {} · {} · пик +{:.2} дБ. Громкость копии снижена на {:.2} дБ.",
                song.title,
                self.name,
                clock(self.frame / RATE),
                20. * self.amplitude.log10(),
                -20. * gain.log10()
            ));
        }
        gain
    }
}

pub fn stereo(file: &Path, song: &Song, audio: &Audio, progress: &Progress) -> Result<Report> {
    let mix = RenderMix::new(song.mix, Monitor::default());
    ensure!(
        song.parts()
            .iter()
            .any(|&i| song.mix.channels[i].routes()[0] & 63 != 0),
        "Нет партий на LINE. В микшере включите хотя бы одну пару OUT и снимите Mute."
    );
    ensure!(
        !file.try_exists()?,
        "Файл уже существует. Выберите другую папку."
    );
    let mut report = Report::default();
    let mut peak = Peak::default();
    progress.stage("Проверяю уровень стереомикса");
    for n in 0..song.frames {
        if n % 8192 == 0 {
            progress.advance(n, song.frames);
        }
        for x in mix.sample(audio, n, &mut [0.; 7]) {
            peak.observe(x, n, "Общий микс")?;
        }
    }
    let gain = peak.protect(song, &mut report);
    let tmp = tempfile::NamedTempFile::new_in(file.parent().context("Укажите папку")?)?;
    let mut writer = WavWriter::create(tmp.path(), spec(2))?;
    progress.stage("Записываю стерео WAV");
    for n in 0..song.frames {
        if n % 8192 == 0 {
            progress.advance(n, song.frames);
        }
        for x in mix.sample(audio, n, &mut [0.; 7]) {
            writer.write_sample(pcm(x * gain))?
        }
    }
    writer.finalize()?;
    tmp.persist_noclobber(file)
        .context("Не удалось сохранить WAV. Выберите другую папку")?;
    Ok(report)
}

fn write_json(file: &Path, value: serde_json::Value) -> Result<()> {
    let bytes = serde_json::to_vec(&value)?;
    ensure!(bytes.len() <= 8192, "JSON больше 8192 байт");
    fs::write(file, &bytes)?;
    ensure!(fs::read(file)? == bytes, "Ошибка чтения JSON");
    Ok(())
}

fn track(
    dir: &Path,
    id: &str,
    song: &Song,
    audio: &Audio,
    label: &str,
    progress: &Progress,
    report: &mut Report,
) -> Result<()> {
    let mut names = vec![];
    let mut routes = vec![];
    for &i in song.parts() {
        for side in ["L", "R"] {
            names.push(format!("{} {side}", NAMES[i]));
        }
        routes.extend(song.mix.channels[i].routes());
    }
    let click = !song.mix.channels[CLICK].muted;
    if click {
        names.push("Click".into());
        routes.push(192)
    }
    let count = routes.len();
    ensure!(
        44 + song.frames * count * 2 <= u32::MAX as usize,
        "Превышен размер WAV"
    );
    ensure!(
        routes.iter().any(|v| *v != 0),
        "У песни «{}» отключены все выходы",
        song.title
    );
    fs::create_dir(dir)?;
    // On the card, route 0 silences a part but its PCM remains available.
    let mut recorded = song.mix;
    for &i in song.parts() {
        recorded.channels[i].muted = false;
    }
    let mix = RenderMix::new(recorded, Monitor::default());
    // Only routed sources can affect the audible mix. Preserve silent channels
    // independently so that enabling them later on the player remains possible.
    let mut peak = Peak::default();
    let mut isolated = [Peak::default(); 6];
    progress.stage(format!("{label} · Проверяю уровни"));

    for n in 0..song.frames {
        if n % 8192 == 0 {
            progress.advance(n, song.frames);
        }
        let mut buses = [[0f32; 2]; 5];
        for &i in song.parts() {
            let ch = song.mix.channels[i];
            for (k, x) in mix.part(audio, i, n).into_iter().enumerate() {
                if ch.muted || (ch.line == 0 && !ch.phones) {
                    isolated[i].observe(x, n, NAMES[i])?;
                    continue;
                }
                peak.observe(x, n, NAMES[i])?;
                if ch.line != 0 {
                    buses[ch.line as usize][k] += x * 0.5;
                }
                if ch.phones {
                    buses[4][k] += x * 0.5;
                }
            }
        }
        if click {
            let tick = mix.tick(n);
            peak.observe(tick, n, NAMES[CLICK])?;
            for v in &mut buses[4] {
                *v += tick * 0.5;
            }
        }
        for i in 1..=4 {
            for v in buses[i] {
                peak.observe(v, n, MONITORS[i])?;
            }
        }
    }
    let gain = peak.protect(song, report);
    let gains: [f32; 6] = std::array::from_fn(|i| {
        if song.mix.channels[i].routes() == [0, 0] {
            isolated[i].gain()
        } else {
            gain
        }
    });
    let file = dir.join("audio.wav");
    let mut writer = WavWriter::create(&file, spec(count as u16))?;
    progress.stage(format!("{label} · Записываю WAV"));
    for n in 0..song.frames {
        if n % 8192 == 0 {
            progress.advance(n, song.frames);
        }
        for &i in song.parts() {
            for x in mix.part(audio, i, n) {
                writer.write_sample(pcm(x * gains[i]))?;
            }
        }
        if click {
            writer.write_sample(pcm(mix.tick(n) * gain))?;
        }
    }
    writer.finalize()?;
    let read = hound::WavReader::open(file)?;
    ensure!(
        read.spec() == spec(count as u16) && read.duration() as usize == song.frames,
        "Неверный WAV"
    );
    write_json(
        &dir.join("track.json"),
        json!({"id":id,"title":song.title,"artist":"","channels":names,"routes":routes,"repeat":false}),
    )
}

// Build the complete directory alongside the destination before exposing it.
pub fn card(
    parent: &Path,
    root: &Path,
    lib: &Library,
    whole_set: bool,
    progress: &Progress,
) -> Result<Report> {
    let mut report = Report::default();
    let dest = parent.join("BTRACK");
    ensure!(
        !dest.try_exists()?,
        "BTRACK уже существует. Выберите другую папку"
    );
    let order = if whole_set {
        lib.order()
    } else {
        std::slice::from_ref(&lib.selected)
    };
    ensure!(
        (1..=128).contains(&order.len()),
        "Нужно от 1 до 128 позиций"
    );
    let tmp = tempfile::tempdir_in(parent)?;
    let tree = tmp.path().join("BTRACK");
    let library = tree.join("library");
    fs::create_dir_all(&library)?;
    fs::create_dir(tree.join("playlists"))?;
    let mut ids = BTreeMap::new();
    let mut sequence = vec![];
    let total = order
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    for &index in order {
        let song = lib.songs.get(index).context("Нет песни")?;
        if !ids.contains_key(&index) {
            let id = format!("{:04}", ids.len() + 1);
            let label = format!("{} из {} · {}", ids.len() + 1, total, song.title);
            progress.stage(format!("{label} · Читаю дорожки"));
            let audio = Audio::load(root, song)?;
            track(
                &library.join(&id),
                &id,
                song,
                &audio,
                &label,
                progress,
                &mut report,
            )?;
            ids.insert(index, id);
        }
        sequence.push(ids[&index].clone());
    }
    if whole_set {
        let playlist = lib.playlist().context("Выберите плейлист")?;
        write_json(
            &tree.join("playlists/live.json"),
            json!({"title":playlist.title,"tracks":sequence,"auto":playlist.auto}),
        )?;
    }
    write_json(&tree.join("settings.json"), json!({"start":sequence[0]}))?;
    ensure!(!dest.try_exists()?, "BTRACK уже существует");
    fs::rename(tree, dest)?;
    Ok(report)
}
