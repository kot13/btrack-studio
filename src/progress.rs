use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

/// Worker-owned updates. The window reads one consistent snapshot per refresh.
#[derive(Default)]
pub struct Progress {
    status: Mutex<(String, Option<usize>)>,
    cancelled: AtomicBool,
}

impl Progress {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
    pub fn check(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.cancelled.load(Ordering::Relaxed),
            "Подготовка отменена"
        );
        Ok(())
    }
    pub fn stage(&self, label: impl Into<String>) {
        *self.status.lock().unwrap() = (label.into(), None);
    }
    pub fn advance(&self, done: usize, total: usize) {
        if total > 0 {
            self.status.lock().unwrap().1 = Some((done * 100 / total).min(100));
        }
    }
    pub fn read(&self) -> (String, Option<usize>) {
        self.status.lock().unwrap().clone()
    }
}
