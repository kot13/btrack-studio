mod device;
mod diagnostics;
mod error;
mod manifest;
mod protocol;
mod session;
#[cfg(test)]
pub(crate) mod tests;
mod transfer;
pub mod upload;

pub use device::ports;
pub use diagnostics::{Job, MIB, Report, Stage, speed};
pub use protocol::HELLO;
use std::sync::{Arc, mpsc};
use std::time::Duration;

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
enum Error {
    Timeout,
    Port(&'static str),
    Invalid(&'static str),
    Device(String),
    Cancelled,
    Mismatch(usize),
    Exhausted(String),
    Upload(String),
}

impl Error {
    fn message(&self) -> String {
        let code = match self {
            Self::Timeout => "TIMEOUT",
            Self::Port(code) | Self::Invalid(code) => code,
            Self::Device(code) => code.as_str(),
            Self::Cancelled => return "Проверка остановлена.".into(),
            Self::Mismatch(offset) => {
                return format!(
                    "DATA · Первое различие на смещении {offset} байт. Проверьте карту и кабель."
                );
            }
            Self::Exhausted(reason) | Self::Upload(reason) => {
                return reason.clone();
            }
        };
        let advice = match code {
            "BUSY" => {
                "Порт занят. Закройте Serial Monitor и другие программы, использующие этот порт."
            }
            "PORT_CHECK" => {
                "Не удалось проверить занятость порта. Проверьте доступ и обновите список."
            }
            "FIRMWARE" => {
                "Нет совместимого приветствия. Для загрузки нужны BT17C/1 или BT17B/1, для диагностики — BT17A.1/7."
            }
            "FILE_EXISTS" => {
                "/BT17A.TMP уже существует. Файл сохранён. Проверьте его происхождение на Mac или выберите другую карту."
            }
            "NO_SPACE" => {
                "На microSD недостаточно места. Уменьшите размер теста или используйте другую карту."
            }
            "SD_PREALLOC" => {
                "Не удалось выделить непрерывный участок. Уменьшите размер теста или смените карту."
            }
            "SD_WRITE" => "Ошибка записи на microSD. Проверьте карту и доступность записи.",
            "SD_REOPEN" | "SD_READ" => {
                "Не удалось прочитать файл. Проверьте microSD на компьютере."
            }
            "SD_SYNC" | "SD_CLOSE" => {
                "Не удалось завершить запись или закрыть файл. Проверьте microSD на компьютере."
            }
            "SD_INIT" | "SD_SPACE" | "SD_CREATE" => {
                "Карта недоступна для теста. Проверьте установку microSD, файловую систему и свободное место."
            }
            "SD_CLEANUP" => {
                "Плеер не смог удалить /BT17A.TMP. Проверьте карту на Mac до следующего запуска."
            }
            "IDLE" | "TIMEOUT" => {
                "Время ожидания истекло. Проверьте кабель и карту, подключитесь заново."
            }
            "USB_CLOSED" => {
                "Связь прервана. Проверьте кабель, обновите список и подключитесь заново."
            }
            "PORT" => {
                "Не удалось открыть или настроить порт. Проверьте доступ и подключение USB Serial."
            }
            "CRC" => "Контрольные суммы не совпали. Проверьте карту и кабель.",
            "SHORT" => "Получен неполный блок. Проверьте кабель и повторите тест.",
            _ => {
                "Ошибка обмена с плеером. Проверьте подключение и версию прошивки, повторите тест."
            }
        };
        format!("{code} · {advice}")
    }
}

trait Link {
    fn send(&mut self, data: &[u8]) -> Result<()>;
    fn line(&mut self, timeout: Duration) -> Result<String>;
    fn greeting(&mut self, timeout: Duration) -> Result<String> {
        self.line(timeout)
    }
    fn payload(&mut self, data: &mut [u8]) -> Result<()>;
    fn discard(&mut self) -> Result<()>;
}

fn identify(port: &mut impl Link) -> Result<&'static str> {
    session::listen(
        port,
        &Job::default(),
        std::time::Instant::now() + Duration::from_secs(5),
    )
}

pub enum Event {
    UploadAvailable(&'static str),
    Connected,
    Completed(Report),
    Failed(String),
}

pub struct Connection {
    requests: mpsc::Sender<(usize, Arc<Job>)>,
    pub events: mpsc::Receiver<Event>,
}

impl Connection {
    pub fn connect(path: String) -> Self {
        let (requests, rx) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        std::thread::spawn(move || {
            let result = device::Port::open(&path)
                .map_err(|e| e.message())
                .and_then(|mut port| serve(&mut port, rx, &tx));
            if let Err(message) = result {
                let _ = tx.send(Event::Failed(message));
            }
        });
        Self { requests, events }
    }

    pub fn start(&self, mib: usize, job: Arc<Job>) {
        // При закрытии потока причина придёт по каналу событий.
        let _ = self.requests.send((mib, job));
    }
}

fn serve(
    port: &mut impl Link,
    requests: mpsc::Receiver<(usize, Arc<Job>)>,
    events: &mpsc::Sender<Event>,
) -> std::result::Result<(), String> {
    use std::time::Instant;
    let firmware = identify(port).map_err(|e| match e {
        Error::Device(_) => e.upload_message(),
        _ => e.message(),
    })?;
    if firmware != HELLO {
        // При обычном подключении плеер остаётся в PLAYER. Порт сразу освобождаем.
        let _ = events.send(Event::UploadAvailable(firmware));
        return Ok(());
    }
    if events.send(Event::Connected).is_err() {
        return Ok(());
    }
    let mut last_hello = Instant::now();
    loop {
        match requests.try_recv() {
            Ok((mib, job)) => {
                let report = diagnostics::diagnose(port, &job, mib * MIB, diagnostics::generate)?;
                if events.send(Event::Completed(report)).is_err() {
                    return Ok(());
                }
                last_hello = Instant::now();
            }
            Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            Err(mpsc::TryRecvError::Empty) => {
                // В покое прошивка повторяет приветствие каждую секунду.
                match port.line(Duration::from_millis(100)) {
                    Ok(line) if line == HELLO => last_hello = Instant::now(),
                    Err(Error::Timeout) if last_hello.elapsed() < Duration::from_secs(5) => {}
                    Err(e) => return Err(e.message()),
                    _ => return Err(Error::Invalid("FIRMWARE").message()),
                }
            }
        }
    }
}
