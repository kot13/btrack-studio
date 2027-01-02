//! Один поток на открытое окно. Порт, временный экспорт и повторное планирование
//! принадлежат ему. Каждая кнопка подтверждения привязана к конкретному сеансу.
pub use super::session::{Stats, Summary};
use super::{Error, Job, Link, Result, device::Port, manifest::Manifest, session};
use crate::{Library, Progress};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, atomic::Ordering, mpsc},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub enum State {
    Connecting,
    Waiting,
    Choose(Vec<String>, mpsc::Sender<String>),
    Preparing,
    Checking(String),
    Ready(String, Summary, mpsc::Sender<()>),
    Sending(Summary, Stats, Instant),
    Failed(String, mpsc::Sender<()>),
    Done(Summary, Stats),
}

struct Shared {
    state: Mutex<State>,
    job: Job,
    preparation: Progress,
    warnings: Mutex<Vec<String>>,
}

pub struct Upload {
    pub title: String,
    pub set: bool,
    pub positions: usize,
    pub start: Instant,
    pub closing: bool,
    shared: Arc<Shared>,
    worker: thread::JoinHandle<()>,
}

impl Upload {
    pub fn start(
        root: PathBuf,
        lib: Library,
        set: bool,
        title: String,
        selected: Option<String>,
    ) -> Self {
        Self::with_ports(
            root,
            lib,
            set,
            title,
            move || {
                let mut ports = scan_ports()?;
                if let Some(path) = &selected {
                    ports.retain(|p| p == path);
                }
                Ok(ports)
            },
            Port::open,
        )
    }

    pub(super) fn with_ports<P: Link>(
        root: PathBuf,
        lib: Library,
        set: bool,
        title: String,
        scan: impl Fn() -> std::result::Result<Vec<String>, String> + Send + 'static,
        open: impl Fn(&str) -> Result<P> + Send + 'static,
    ) -> Self {
        let positions = if set { lib.order().len() } else { 1 };
        let shared = Arc::new(Shared {
            state: Mutex::new(State::Connecting),
            job: Job::default(),
            preparation: Progress::default(),
            warnings: Mutex::default(),
        });
        let task = shared.clone();
        let worker = thread::spawn(move || task.run(root, lib, set, scan, open));
        Self {
            title,
            set,
            positions,
            start: Instant::now(),
            closing: false,
            shared,
            worker,
        }
    }
    pub fn state(&self) -> State {
        self.shared.state.lock().unwrap().clone()
    }
    pub fn preparation(&self) -> (String, Option<usize>) {
        self.shared.preparation.read()
    }
    pub fn warnings(&self) -> Vec<String> {
        self.shared.warnings.lock().unwrap().clone()
    }
    pub fn finished(&self) -> bool {
        self.worker.is_finished()
    }
    pub fn stopping(&self) -> bool {
        !self.finished() && self.shared.job.cancel.load(Ordering::Relaxed)
    }
    pub fn cancel(&mut self, close: bool) {
        let state = self.shared.state.lock().unwrap();
        let close = close || !matches!(*state, State::Sending(..));
        self.closing |= close;
        if close {
            self.shared.preparation.cancel();
        }
        self.shared.job.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        self.cancel(true);
    }
}

#[cfg(not(test))]
use super::device::ports as scan_ports;

// Тесты GPUI никогда не открывают физические устройства.
#[cfg(test)]
fn scan_ports() -> std::result::Result<Vec<String>, String> {
    Ok(vec![])
}

const TICK: Duration = Duration::from_millis(200);

impl Shared {
    fn show(&self, state: State) {
        *self.state.lock().unwrap() = state;
    }

    fn discover<P: Link>(
        &self,
        scan: &impl Fn() -> std::result::Result<Vec<String>, String>,
        open: &impl Fn(&str) -> Result<P>,
    ) -> Result<String> {
        loop {
            self.job.check()?;
            let ports = scan().map_err(Error::Upload)?;
            if ports.is_empty() {
                self.show(State::Waiting);
                thread::sleep(TICK);
                continue;
            }
            if ports.len() == 1 {
                return Ok(ports[0].clone());
            }
            self.show(State::Connecting);
            let mut candidates = vec![];
            let mut errors = vec![];
            for path in &ports {
                self.job.check()?;
                match open(path).and_then(|mut p| session::handshake(&mut p, &self.job, true)) {
                    Ok(_) => candidates.push(path.clone()),
                    Err(Error::Device(code))
                        if matches!(code.as_str(), "PLAYER_BUSY" | "UNSAVED" | "SD_INIT") =>
                    {
                        candidates.push(path.clone())
                    }
                    Err(e) => errors.push(format!("{path} · {}", e.upload_message())),
                }
            }
            match candidates.len() {
                0 => return Err(Error::Upload(errors.join("\n"))),
                1 => return Ok(candidates.remove(0)),
                _ => {}
            }
            let (choose, rx) = mpsc::channel();
            self.show(State::Choose(candidates.clone(), choose));
            loop {
                self.job.check()?;
                if let Ok(path) = rx.recv_timeout(TICK)
                    && candidates.contains(&path)
                {
                    return Ok(path);
                }
                if scan().map_err(Error::Upload)? != ports {
                    break;
                }
            }
        }
    }

    fn attempt(
        &self,
        path: String,
        manifest: &Manifest,
        mut port: impl Link,
    ) -> Result<(Summary, Stats)> {
        let plan = session::plan(&mut port, &self.job, manifest)?;
        let (confirm, rx) = mpsc::channel();
        self.show(State::Ready(path, plan.summary.clone(), confirm));
        let waiting = Instant::now();
        loop {
            self.job.check()?;
            // Прошивка ограничивает ожидание команды 300 секундами.
            if waiting.elapsed() >= Duration::from_secs(240) {
                return Err(Error::Timeout);
            }
            if rx.recv_timeout(TICK).is_ok() {
                break;
            }
            match super::transfer::reply(&mut port, Duration::from_millis(5)) {
                Err(Error::Timeout) => {}
                Err(e) => return Err(e),
                Ok(_) => return Err(Error::Invalid("CHANGED")),
            }
        }
        let start = Instant::now();
        let stats = session::send(&mut port, &self.job, &plan, |stats| {
            self.show(State::Sending(plan.summary.clone(), stats.clone(), start));
        })?;
        Ok((plan.summary, stats))
    }

    fn run<P: Link>(
        &self,
        root: PathBuf,
        lib: Library,
        set: bool,
        scan: impl Fn() -> std::result::Result<Vec<String>, String>,
        open: impl Fn(&str) -> Result<P>,
    ) {
        let mut manifest = None;
        loop {
            self.show(State::Connecting);
            let result = self.discover(&scan, &open).and_then(|path| {
                if manifest.is_none() {
                    self.show(State::Preparing);
                    let export = Manifest::prepare(&root, &lib, set, &self.preparation, &self.job)?;
                    *self.warnings.lock().unwrap() = export.warnings.clone();
                    manifest = Some(export);
                }
                self.job.check()?;
                self.show(State::Checking(path.clone()));
                let port = open(&path)?;
                self.attempt(path, manifest.as_ref().unwrap(), port)
            });
            let err = match result {
                Ok((summary, stats)) => {
                    self.show(State::Done(summary, stats));
                    return;
                }
                Err(e) => e,
            };
            if self.preparation.check().is_err() {
                return;
            }
            let mut text = err.upload_message();
            let sending = if let State::Sending(_, stats, _) = &*self.state.lock().unwrap() {
                if !stats.saved.is_empty() {
                    text.push_str(&format!(
                        " Подтверждено на карте — {}.",
                        stats.saved.join(", ")
                    ));
                }
                true
            } else {
                false
            };

            let (retry, rx) = mpsc::channel();
            let previous = scan().ok();
            {
                let mut state = self.state.lock().unwrap();
                self.job.cancel.store(false, Ordering::Relaxed);
                *state = State::Failed(text, retry);
            }
            loop {
                if self.job.check().is_err() || self.preparation.check().is_err() {
                    return;
                }
                if rx.recv_timeout(TICK).is_ok() {
                    break;
                }
                // При переподключении до записи заново читаем карту. После сбоя
                // передачи повтор возможен только по явной команде пользователя.
                if !sending && scan().ok() != previous {
                    break;
                }
            }
        }
    }
}
