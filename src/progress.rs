use std::sync::Mutex;

/// Worker-owned updates. The window reads one consistent snapshot per refresh.
#[derive(Default)]
pub struct Progress(Mutex<(String, Option<usize>)>);

impl Progress {
    pub fn stage(&self, label: impl Into<String>) {
        *self.0.lock().unwrap() = (label.into(), None);
    }
    pub fn advance(&self, done: usize, total: usize) {
        if total > 0 {
            self.0.lock().unwrap().1 = Some((done * 100 / total).min(100));
        }
    }
    pub fn read(&self) -> (String, Option<usize>) {
        self.0.lock().unwrap().clone()
    }
}
