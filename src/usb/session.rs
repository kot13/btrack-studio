//! BT17C/1 и BT17B/1, ревизия dd8ed46. До подтверждения доступны только OPEN и PLAN.
use super::{
    Error, Job, Link, Result,
    manifest::{Manifest, encode, playlist_key},
    protocol::{BLOCK, GROUP, Group, decimal, request},
    transfer,
};
use std::{
    collections::HashMap,
    fs::File,
    io::{Cursor, Read, Seek},
    path::PathBuf,
    time::{Duration, Instant},
};

const PLAYER: &str = "BT17C/1";
const LOADER: &str = "BT17B/1";

fn receive(port: &mut impl Link, job: &Job, deadline: Instant, greeting: bool) -> Result<String> {
    loop {
        job.check()?;
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::Timeout);
        }
        let wait = left.min(Duration::from_millis(200));
        let result = if greeting {
            port.greeting(wait)
        } else {
            port.line(wait)
        };
        match result {
            Err(Error::Timeout) if wait < left => continue,
            Ok(line) if line.starts_with("ERR ") => return Err(Error::Device(line[4..].into())),
            result => return result,
        }
    }
}

// Пассивное опознание общее для окна устройства и загрузки. У плеера
// между приветствиями встречаются длинные строки статистики с UTF-8.
pub(super) fn listen(port: &mut impl Link, job: &Job, deadline: Instant) -> Result<&'static str> {
    loop {
        let line = receive(port, job, deadline, true).map_err(|e| match e {
            Error::Timeout | Error::Invalid("HEADER") => Error::Invalid("FIRMWARE"),
            e => e,
        })?;
        match line.as_str() {
            super::HELLO => return Ok(super::HELLO),
            LOADER => return Ok(LOADER),
            "BT17C/1 READY" => return Ok(PLAYER),
            "BT17C/1 PLAYER_BUSY" | "BT17C/1 UNSAVED" | "BT17C/1 SD_INIT" => {
                return Err(Error::Device(line[8..].into()));
            }
            s if [
                "LIB ", "BT17C ", "MIX ", "TOUCH ", "DIAG ", "SELECT ", "SKIP ", "ENC ",
            ]
            .iter()
            .any(|prefix| s.starts_with(prefix)) => {}
            _ => return Err(Error::Invalid("FIRMWARE")),
        }
    }
}

pub fn handshake(port: &mut impl Link, job: &Job, probe: bool) -> Result<&'static str> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let firmware = listen(port, job, deadline)?;
    if firmware == super::HELLO {
        return Err(Error::Invalid("FIRMWARE"));
    }
    if !probe && firmware == PLAYER {
        job.check()?;
        port.send(b"U")?;
        loop {
            match listen(port, job, deadline)? {
                LOADER => break,
                PLAYER => continue,
                _ => return Err(Error::Invalid("FIRMWARE")),
            }
        }
    }
    Ok(firmware)
}

fn ask(port: &mut impl Link, job: &Job, command: &str) -> Result<String> {
    job.check()?;
    if command.len() > 119 {
        return Err(Error::Invalid("COMMAND"));
    }
    port.send(format!("{command}\n").as_bytes())?;
    let timeout = if command.starts_with("PLAN ") || command.starts_with("COMMIT ") {
        300
    } else {
        120
    };
    let deadline = Instant::now() + Duration::from_secs(timeout);
    loop {
        let line = receive(port, job, deadline, false)?;
        if command != "OPEN" || line != LOADER {
            return Ok(line);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Summary {
    pub firmware: &'static str,
    pub free_bytes: u64,
    pub tracks: usize,
    pub playlists: usize,
    pub new_tracks: usize,
    pub have: usize,
    pub new_lists: usize,
    pub bytes: usize,
}

struct Pending {
    key: String,
    target: String,
    title: String,
    wav: Option<PathBuf>,
    size: usize,
    crc: u32,
    json: Vec<u8>,
}

pub struct Plan {
    pub summary: Summary,
    revision: String,
    clusters: usize,
    pending: Vec<Pending>,
}

pub fn plan(port: &mut impl Link, job: &Job, export: &Manifest) -> Result<Plan> {
    let firmware = handshake(port, job, false)?;
    let card = ask(port, job, "OPEN")?;
    let fields = card.split(' ').collect::<Vec<_>>();
    let ["CARD", free, cluster, tracks, lists, revision, "T,P"] = fields.as_slice() else {
        return Err(Error::Invalid("CARD"));
    };
    let number = |s: &str| decimal(s).map(|v| v as usize).ok_or(Error::Invalid("CARD"));
    let (free, cluster, tracks, playlists) = (
        number(free)?,
        number(cluster)?,
        number(tracks)?,
        number(lists)?,
    );
    if cluster == 0
        || tracks > 256
        || playlists > 24
        || revision.len() != 8
        || !revision
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())
    {
        return Err(Error::Invalid("CARD"));
    }
    let summary = Summary {
        firmware,
        free_bytes: free as u64 * cluster as u64,
        tracks,
        playlists,
        new_tracks: 0,
        have: 0,
        new_lists: 0,
        bytes: 0,
    };
    let mut plan = Plan {
        summary,
        revision: revision.to_string(),
        clusters: 2,
        pending: vec![],
    };
    let mut targets = HashMap::<String, String>::new();
    // ID песни входит в передаваемый JSON, но не в её ключ. Для списка
    // ключ можно вычислить лишь после назначения всех ID.
    for song in &export.songs {
        let (reply, id) = reserve(port, job, "T", &song.key)?;
        if targets.values().any(|v| v == &id) {
            return Err(Error::Invalid("CONFLICT"));
        }
        let mut track = song.track.clone();
        let source = track.id.replace(id.clone()).ok_or(Error::Invalid("JSON"))?;
        targets.insert(source, id.clone());
        let json = encode(&track)?;
        plan.include(
            &reply,
            cluster,
            Pending {
                key: song.key.clone(),
                target: format!("T {id}"),
                title: track.title,
                wav: Some(song.path.clone()),
                size: song.size,
                crc: song.crc,
                json,
            },
        )?;
    }
    if let Some(mut list) = export.list.clone() {
        for source in &mut list.tracks {
            *source = targets.get(source).ok_or(Error::Invalid("JSON"))?.clone();
        }
        let json = encode(&list)?;
        let key = playlist_key(&json);
        let (reply, id) = reserve(port, job, "P", &key)?;
        plan.include(
            &reply,
            cluster,
            Pending {
                key,
                target: format!("P {id}"),
                title: list.title,
                wav: None,
                size: 0,
                crc: 0,
                json,
            },
        )?;
    }
    let summary = &plan.summary;
    if tracks + summary.new_tracks > 256 || playlists + summary.new_lists > 24 {
        return Err(Error::Invalid("CATALOG_FULL"));
    }
    if !plan.pending.is_empty() && plan.clusters > free {
        return Err(Error::Invalid("NO_SPACE"));
    }
    Ok(plan)
}

fn reserve(port: &mut impl Link, job: &Job, kind: &str, key: &str) -> Result<(String, String)> {
    let reply = ask(port, job, &format!("PLAN {kind} {key}"))?;
    let id = reply
        .split(' ')
        .nth(2)
        .filter(|s| s.len() == 4 && s.bytes().all(|c| c.is_ascii_digit()) && *s != "0000")
        .ok_or(Error::Invalid("PLAN"))?
        .to_owned();
    Ok((reply, id))
}

impl Pending {
    fn description(&self) -> String {
        format!(
            "{} {} {:08X} {} {:08X}",
            self.target,
            self.size,
            self.crc,
            self.json.len(),
            crc32fast::hash(&self.json)
        )
    }
}

impl Plan {
    fn include(&mut self, reply: &str, cluster: usize, item: Pending) -> Result<()> {
        let track = item.wav.is_some();
        if reply.starts_with("HAVE ") {
            if reply != format!("HAVE {}", item.description()) {
                return Err(Error::Invalid("HAVE"));
            }
            self.summary.have += usize::from(track);
            return Ok(());
        }
        if reply != format!("NEW {}", item.target) {
            return Err(Error::Invalid("PLAN"));
        }
        self.summary.bytes += item.size + item.json.len();
        self.summary.new_tracks += usize::from(track);
        self.summary.new_lists += usize::from(!track);
        self.clusters += item.size.div_ceil(cluster) + item.json.len().div_ceil(cluster) + 3;
        self.pending.push(item);
        Ok(())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub stage: &'static str,
    pub track: usize,
    pub title: String,
    pub written: usize,
    pub verified: usize,
    pub writing: Duration,
    pub reading: Duration,
    pub elapsed: Duration,
    pub retries: usize,
    pub saved: Vec<String>,
}

impl Stats {
    pub fn remaining(&self, total: usize) -> Option<Duration> {
        if self.written == 0 {
            return None;
        }
        let write = self.writing.as_secs_f64() / self.written as f64;
        let read = if self.verified == 0 {
            write
        } else {
            self.reading.as_secs_f64() / self.verified as f64
        };
        Some(Duration::from_secs_f64(
            write * (total - self.written) as f64 + read * (total - self.verified) as f64,
        ))
    }
}

struct Transfer<'a, P, F> {
    port: &'a mut P,
    job: &'a Job,
    stats: Stats,
    started: Instant,
    initial_retries: usize,
    update: F,
}

impl<P: Link, F: FnMut(&Stats)> Transfer<'_, P, F> {
    fn stage(&mut self, stage: &'static str) {
        self.stats.stage = stage;
        self.stats.elapsed = self.started.elapsed();
        self.stats.retries = self.job.snapshot().retries - self.initial_retries;
        (self.update)(&self.stats);
    }

    fn file(
        &mut self,
        command: &str,
        mut src: impl Read + Seek,
        size: usize,
        expected: u32,
    ) -> Result<()> {
        let ready = ask(self.port, self.job, command)?;
        let us = ready
            .strip_prefix("READY ")
            .and_then(decimal)
            .ok_or(Error::Invalid("READY"))?;
        let result = self.binary(&mut src, size, Duration::from_micros(us.into()));
        // ABRT допустим только на границе бинарных запросов, до END2.
        if let Err(reason @ (Error::Cancelled | Error::Exhausted(_) | Error::Upload(_))) = &result
            && let Err(e) = transfer::abort(self.port)
        {
            return Err(Error::Upload(format!(
                "{} Прерывание не подтверждено. {}",
                reason.upload_message(),
                e.upload_message()
            )));
        }
        let (sent, received, mismatch) = result?;
        self.port.send(&request(b"END2", size, 0))?;
        let line = transfer::reply(self.port, Duration::from_secs(15))?;
        if let Some(offset) = mismatch {
            return Err(Error::Mismatch(offset));
        }
        if sent != expected || received != expected || line != format!("CHECKED {expected:08X}") {
            return Err(Error::Invalid("CHECKED"));
        }
        Ok(())
    }

    fn binary(
        &mut self,
        src: &mut (impl Read + Seek),
        size: usize,
        allocation: Duration,
    ) -> Result<(u32, u32, Option<usize>)> {
        let start = Instant::now();
        let base = self.stats.writing + allocation;
        let mut buf = vec![0; GROUP];
        let mut sent = crc32fast::Hasher::new();
        for offset in (0..size).step_by(GROUP) {
            let data = &mut buf[..GROUP.min(size - offset)];
            src.read_exact(data)?;
            transfer::put(self.port, self.job, size, Group::new(offset, data))?;
            sent.update(data);
            self.stats.written += data.len();
            self.stats.writing = base + start.elapsed();
            self.stage("Запись на карту памяти");
        }
        let start = Instant::now();
        let base = self.stats.reading;
        src.rewind()?;
        let mut received = crc32fast::Hasher::new();
        let mut block = vec![0; BLOCK];
        let mut mismatch = None;
        for offset in (0..size).step_by(BLOCK) {
            let n = BLOCK.min(size - offset);
            src.read_exact(&mut buf[..n])?;
            transfer::get(self.port, self.job, offset, &mut block[..n])?;
            received.update(&block[..n]);
            if buf[..n] != block[..n] && mismatch.is_none() {
                mismatch = buf[..n]
                    .iter()
                    .zip(&block)
                    .position(|(a, b)| a != b)
                    .map(|i| offset + i);
            }
            self.stats.verified += n;
            self.stats.reading = base + start.elapsed();
            self.stage("Проверка целостности");
        }
        self.job.check()?;
        Ok((sent.finalize(), received.finalize(), mismatch))
    }

    fn store(&mut self, item: &Pending) -> Result<()> {
        self.stats.title = item.title.clone();
        let put = format!("PUT {} {}", item.key, item.description());
        let save = if item.wav.is_some() {
            "Сохранение трека"
        } else {
            "Сохранение плейлиста"
        };
        let command = if let Some(path) = &item.wav {
            self.stats.track += 1;
            self.stage("Запись трека");
            let file = File::open(path)?;
            if file.metadata()?.len() != item.size as u64 {
                return Err(Error::Invalid("WAV"));
            }
            self.file(&put, file, item.size, item.crc)?;
            "META"
        } else {
            self.stats.track = 0;
            &put
        };
        self.stage(save);
        self.file(
            command,
            Cursor::new(&item.json),
            item.json.len(),
            crc32fast::hash(&item.json),
        )?;
        self.stage(save);
        let saved =
            ask(self.port, self.job, &format!("COMMIT {}", item.key)).map_err(|e| match e {
                Error::Device(_) | Error::Cancelled => e,
                _ => Error::Upload(format!(
                    "{} {}",
                    Error::Invalid("SAVED").upload_message(),
                    e.upload_message()
                )),
            })?;
        if saved != format!("SAVED {}", item.target) {
            return Err(Error::Invalid("SAVED"));
        }
        self.stats.saved.push(item.target.clone());
        self.stage(save);
        Ok(())
    }
}

pub fn send(
    port: &mut impl Link,
    job: &Job,
    plan: &Plan,
    update: impl FnMut(&Stats),
) -> Result<Stats> {
    let mut tx = Transfer {
        port,
        job,
        stats: Stats::default(),
        initial_retries: job.snapshot().retries,
        started: Instant::now(),
        update,
    };
    tx.stage("Проверка содержимого карты");
    if !plan.pending.is_empty() {
        let command = format!("BEGIN {} {}", plan.revision, plan.clusters);
        if ask(tx.port, job, &command)? != "GO" {
            return Err(Error::Invalid("BEGIN"));
        }
        for item in &plan.pending {
            tx.store(item)?;
        }
    }
    tx.stage("Обновление библиотеки");
    if ask(tx.port, job, "END")? != "DONE" {
        return Err(Error::Invalid("DONE"));
    }
    tx.stage("Завершение");
    Ok(tx.stats)
}
