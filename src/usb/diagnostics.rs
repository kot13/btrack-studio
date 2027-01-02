use super::{Error, Link, Result, protocol::*, transfer};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tiny_keccak::{Hasher, Shake};

pub const MIB: usize = 1024 * 1024;

pub fn generate(offset: usize, data: &mut [u8]) {
    let mut shake = Shake::v256();
    shake.update(b"BT17A");
    shake.update(&(offset as u32).to_le_bytes());
    shake.finalize(data);
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Stage {
    #[default]
    Connecting,
    Card,
    Writing,
    Reading,
    Integrity,
    Finishing,
}

#[derive(Clone, Copy)]
pub struct Snapshot {
    pub stage: Stage,
    pub bytes: usize,
    pub retries: usize,
    pub since: Instant,
    pub allocation: Duration,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            stage: Stage::Connecting,
            bytes: 0,
            retries: 0,
            since: Instant::now(),
            allocation: Duration::ZERO,
        }
    }
}

#[derive(Default)]
pub struct Job {
    pub cancel: AtomicBool,
    progress: Mutex<Snapshot>,
}

impl Job {
    pub(super) fn check(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        Ok(())
    }
    pub fn snapshot(&self) -> Snapshot {
        *self.progress.lock().unwrap()
    }
    fn start(&self, stage: Stage, allocation: Duration) -> Instant {
        let snapshot = Snapshot {
            stage,
            allocation,
            ..Default::default()
        };
        *self.progress.lock().unwrap() = snapshot;
        snapshot.since
    }
    pub(super) fn retry(&self) {
        self.progress.lock().unwrap().retries += 1;
    }
    fn advance(&self, bytes: usize) {
        self.progress.lock().unwrap().bytes = bytes;
    }
}

#[derive(Debug)]
pub struct Report {
    pub size: usize,
    pub write: Duration,
    pub read: Duration,
    pub write_retries: usize,
    pub read_retries: usize,
    pub allocation_us: u32,
    pub sd: Storage,
    pub sent: u32,
    pub card: u32,
    pub received: u32,
}

pub fn speed(bytes: usize, time: Duration) -> f64 {
    bytes as f64 / 1e6 / time.as_secs_f64().max(1e-9)
}

impl Report {
    pub fn slow(&self) -> bool {
        self.size == 256 * MIB && speed(self.size, self.write) < 5.
    }
}

pub fn diagnose(
    port: &mut impl Link,
    job: &Job,
    size: usize,
    mut fill: impl FnMut(usize, &mut [u8]),
) -> std::result::Result<Report, String> {
    if !(1..=1024 * MIB).contains(&size) {
        return Err(Error::Invalid("BAD_SIZE").message());
    }
    job.check().map_err(|e| e.message())?;
    job.start(Stage::Card, Duration::ZERO);
    let mut cleaned = false;
    let mut run = || -> Result<Report> {
        let allocation_us = transfer::begin(port, size)?;
        let allocation = Duration::from_micros(allocation_us.into());
        let start = job.start(Stage::Writing, allocation);
        let mut group = vec![0; GROUP];
        let mut sent = crc32fast::Hasher::new();
        let mut sd = None;
        for offset in (0..size).step_by(GROUP) {
            let data = &mut group[..GROUP.min(size - offset)];
            fill(offset, data);
            sd = transfer::put(port, job, size, Group::new(offset, data))?;
            sent.update(data);
            job.advance(offset + data.len());
        }
        let write = start.elapsed() + allocation;
        let sd = sd.ok_or(Error::Invalid("STORED"))?;
        let write_retries = job.snapshot().retries;
        let sent = sent.finalize();

        let start = job.start(Stage::Reading, Duration::ZERO);
        let mut received = crc32fast::Hasher::new();
        let mut block = vec![0; BLOCK];
        let mut mismatch = None;
        let mut offset = 0;
        while offset < size {
            let data = &mut group[..GROUP.min(size - offset)];
            fill(offset, data);
            for expected in data.chunks(BLOCK) {
                let got = &mut block[..expected.len()];
                transfer::get(port, job, offset, got)?;
                received.update(got);
                if got != expected && mismatch.is_none() {
                    mismatch = got
                        .iter()
                        .zip(expected)
                        .position(|(a, b)| a != b)
                        .map(|i| offset + i);
                }
                offset += got.len();
                job.advance(offset);
            }
        }
        let read_retries = job.snapshot().retries;
        let received = received.finalize();
        job.check()?;
        job.start(Stage::Integrity, Duration::ZERO);
        let card = transfer::finish(port, size)?;
        cleaned = true;
        let read = start.elapsed();
        job.start(Stage::Finishing, Duration::ZERO);
        if let Some(offset) = mismatch {
            return Err(Error::Mismatch(offset));
        }
        if sent != card || sent != received {
            return Err(Error::Invalid("CRC"));
        }
        Ok(Report {
            size,
            write,
            read,
            write_retries,
            read_retries,
            allocation_us,
            sd,
            sent,
            card,
            received,
        })
    };
    run().map_err(|err| {
        let mut message = err.message();
        match &err {
            Error::Cancelled | Error::Exhausted(_) if !cleaned => match transfer::abort(port) {
                Ok(()) => cleaned = true,
                Err(e) => message.push_str(&format!(" {}", e.message())),
            },
            Error::Device(code)
                if matches!(
                    code.as_str(),
                    "FILE_EXISTS" | "NO_SPACE" | "SD_INIT" | "SD_SPACE" | "SD_CREATE" | "BAD_SIZE"
                ) =>
            {
                return message;
            }
            _ => {}
        }
        if cleaned {
            message.push_str(" /BT17A.TMP удалён.");
        } else {
            message.push_str(" Удаление /BT17A.TMP не подтверждено. Проверьте карту на Mac.");
        }
        message
    })
}
