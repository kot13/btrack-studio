use super::*;
use crate::usb::device::Port;
use std::{
    ffi::CStr,
    fs::{self, File},
    io::Write,
    os::fd::FromRawFd,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::atomic::Ordering,
};

pub(super) fn pair() -> (File, File, String) {
    let (mut master, mut slave) = (-1, -1);
    let mut name = [0; 1024];
    // SAFETY: openpty создаёт два новых дескриптора и записывает путь с нулём.
    unsafe {
        assert_eq!(
            libc::openpty(
                &mut master,
                &mut slave,
                name.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut()
            ),
            0
        );
        (
            File::from_raw_fd(master),
            File::from_raw_fd(slave),
            CStr::from_ptr(name.as_ptr()).to_str().unwrap().to_owned(),
        )
    }
}

#[test]
fn busy_and_unplugged() {
    let (master, slave, name) = pair();
    let mut monitor = Command::new("/bin/cat")
        .stdin(slave)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let result = Port::open_serial(&name);
    let _ = monitor.kill();
    monitor.wait().unwrap();
    assert!(
        matches!(result, Err(Error::Port("BUSY"))),
        "{:?}",
        result.err()
    );
    let mut port = Port::open_serial(&name).unwrap();
    drop(master);
    assert!(matches!(
        identify(&mut port),
        Err(Error::Port("USB_CLOSED"))
    ));
}

#[test]
fn bt15b_receives_nothing() {
    use std::os::fd::AsRawFd;
    let (mut master, slave, name) = pair();
    drop(slave);
    let mut port = Port::open_serial(&name).unwrap();
    master.write_all(b"BT15B READY\n").unwrap();
    assert!(matches!(
        identify(&mut port),
        Err(Error::Invalid("FIRMWARE"))
    ));
    let mut p = libc::pollfd {
        fd: master.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    assert_eq!(unsafe { libc::poll(&mut p, 1, 50) }, 0);
}

#[derive(PartialEq, Copy, Clone)]
enum Fault {
    None,
    Corrupt,
    Short,
    Header,
    Lost,
    Read,
    Exhaust,
    Stop,
    Unplug,
    Card,
}

struct Board {
    port: Port,
    child: Child,
    dir: tempfile::TempDir,
    job: std::sync::Arc<Job>,
    fault: Fault,
    puts: Vec<usize>,
    replies: Vec<String>,
    aborts: usize,
}

impl Drop for Board {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Board {
    fn new(binary: &PathBuf, fault: Fault, env: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (master, slave, name) = pair();
        drop(slave);
        let mut port = Port::open_serial(&name).unwrap();
        let child = Command::new(binary)
            .arg("0")
            .stdin(master)
            .current_dir(dir.path())
            .env("FAST_TIMEOUT", "1")
            .env(env, "1")
            .spawn()
            .unwrap();
        identify(&mut port).unwrap();
        Self {
            port,
            child,
            dir,
            job: Default::default(),
            fault,
            puts: vec![],
            replies: vec![],
            aborts: 0,
        }
    }

    fn file(&self) -> PathBuf {
        self.dir.path().join("BT17A.TMP")
    }
}

impl Link for Board {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        if data.starts_with(b"ABRT") {
            self.aborts += 1;
        }
        if data.starts_with(b"PUT4") {
            self.puts.push(data.len());
            if self.puts.len() == 1 || self.fault == Fault::Exhaust {
                match self.fault {
                    Fault::Short => return self.port.send(&data[..data.len() - 1]),
                    Fault::Header => return self.port.send(&data[1..]),
                    Fault::Corrupt | Fault::Exhaust => {
                        let mut damaged = data.to_vec();
                        damaged[32
                            + if self.fault == Fault::Exhaust {
                                0
                            } else {
                                BLOCK
                            }] ^= 1;
                        return self.port.send(&damaged);
                    }
                    _ => {}
                }
            }
        }
        self.port.send(data)
    }

    fn line(&mut self, timeout: Duration) -> Result<String> {
        let line = self.port.line(timeout)?;
        if self.fault == Fault::Corrupt {
            self.replies.push(line.clone());
        }
        match self.fault {
            Fault::Lost
                if (line.starts_with("ACK ") || line.starts_with("STORED "))
                    && self.puts.len() % 2 == 1 =>
            {
                return Err(Error::Timeout);
            }
            Fault::Read if line.starts_with("DATA 0 ") => {
                self.fault = Fault::None;
                return Ok("DATA 1 1 00000000".into());
            }
            Fault::Stop if line.starts_with("ACK ") => {
                self.job.cancel.store(true, Ordering::Relaxed)
            }
            Fault::Unplug if line.starts_with("ACK ") => {
                self.child.kill().unwrap();
                self.child.wait().unwrap();
            }
            Fault::Card if line.starts_with("STORED ") => {
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .open(self.file())
                    .unwrap();
                file.write_all(&[255]).unwrap();
            }
            _ => {}
        }
        Ok(line)
    }
    fn payload(&mut self, data: &mut [u8]) -> Result<()> {
        self.port.payload(data)
    }
    fn discard(&mut self) -> Result<()> {
        self.port.discard()
    }
}

#[test]
#[ignore = "Нужны BTRACK_REPO и C++17 для имитатора Teensy"]
fn teensy() {
    let root = PathBuf::from(std::env::var_os("BTRACK_REPO").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("device");
    assert!(
        Command::new("clang++")
            .current_dir(root)
            .args([
                "-std=c++17",
                "-O2",
                "-DBT17A1",
                "-Itests/bt17a",
                "tests/bt17a/device.cpp",
                "-o"
            ])
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let data = sample();
    for fault in [
        Fault::Corrupt,
        Fault::Short,
        Fault::Header,
        Fault::Lost,
        Fault::Read,
        Fault::Stop,
        Fault::Exhaust,
        Fault::Unplug,
        Fault::Card,
    ] {
        let mut board = Board::new(&binary, fault, "TEST");
        let job = board.job.clone();
        let result = diagnose(&mut board, &job, data.len(), |offset, buf| {
            buf.copy_from_slice(&data[offset..offset + buf.len()]);
        });
        if fault == Fault::Unplug {
            assert!(result.unwrap_err().contains("не подтверждено"));
            continue;
        }
        assert!(!board.file().exists());
        match fault {
            Fault::Stop | Fault::Exhaust => {
                assert!(result.is_err());
                assert_eq!(board.aborts, 1);
            }
            Fault::Card => assert!(result.unwrap_err().contains("смещении 0")),
            _ => {
                let r = result.unwrap();
                assert_eq!(r.card, 0x3896a63c);
                assert_eq!(r.read_retries, usize::from(fault == Fault::Read));
                assert_eq!(
                    r.write_retries,
                    match fault {
                        Fault::Lost => 2,
                        Fault::Read => 0,
                        _ => 1,
                    }
                );
                if fault == Fault::Corrupt {
                    assert_eq!(board.puts, [32 + GROUP, 32 + BLOCK, 32 + 9]);
                    let v = vector();
                    let lines = &board.replies;
                    assert_eq!(lines[1], v["nak"]);
                    assert_eq!(lines[2], v["ack"]);
                    assert!(lines[3].starts_with(v["stored_prefix"].as_str().unwrap()));
                    assert_eq!(lines[lines.len() - 2], v["data_tail"]);
                    assert_eq!(lines[lines.len() - 1], v["done"]);
                }
            }
        }
    }
    for (flag, code) in [
        ("FULL", "NO_SPACE"),
        ("NO_EXTENT", "SD_PREALLOC"),
        ("SHORT_WRITE", "SD_WRITE"),
        ("EXISTS", "FILE_EXISTS"),
    ] {
        let mut board = Board::new(&binary, Fault::None, flag);
        if flag == "EXISTS" {
            fs::write(board.file(), b"keep").unwrap();
        }
        let err = diagnose(&mut board, &Job::default(), MIB, generate).unwrap_err();
        assert!(err.contains(code), "{err}");
        if flag == "EXISTS" {
            assert_eq!(fs::read(board.file()).unwrap(), b"keep");
        } else {
            assert!(!board.file().exists());
        }
    }
    // Как в окне Studio, два запуска в одном подключении, без повторного открытия.
    let mut board = Board::new(&binary, Fault::None, "TEST");
    let file = board.file();
    let (tx, rx) = mpsc::channel();
    let (events, results) = mpsc::channel();
    let worker = std::thread::spawn(move || serve(&mut board, rx, &events));
    assert!(matches!(results.recv().unwrap(), Event::Connected));
    for (mib, crc) in [(1, 0x2c77e7f5), (256, 0xea45272f)] {
        tx.send((mib, Arc::new(Job::default()))).unwrap();
        let Event::Completed(r) = results.recv().unwrap() else {
            panic!("Нет отчёта");
        };
        assert_eq!(r.card, crc);
        assert!(!file.exists());
    }
    drop(tx);
    worker.join().unwrap().unwrap();
}
