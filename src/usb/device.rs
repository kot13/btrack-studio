//! Один владелец порта. Обнаружение читает только имена в /dev.
use super::{Error, Link, Result};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    time::{Duration, Instant},
};

const PREFIX: &str = "/dev/cu.usbmodem";

pub fn ports() -> std::result::Result<Vec<String>, String> {
    let mut ports = Vec::new();
    for entry in fs::read_dir("/dev")
        .map_err(|_| Error::Port("PORT").message())?
        .flatten()
    {
        if let Ok(path) = entry.path().into_os_string().into_string()
            && path.starts_with(PREFIX)
        {
            ports.push(path);
        }
    }
    ports.sort();
    Ok(ports)
}

// TIOCEXCL предотвращает только последующие открытия. Проверяем также
// уже открытые дескрипторы для обоих имён одного устройства (cu и tty).
#[cfg(target_os = "macos")]
fn check_owner(path: &str, opened: bool) -> Result<()> {
    use std::ffi::CString;
    unsafe extern "C" {
        fn proc_listpidspath(
            kind: u32,
            info: u32,
            path: *const libc::c_char,
            flags: u32,
            buffer: *mut libc::c_void,
            size: i32,
        ) -> i32;
    }
    for name in std::iter::once(path.to_string()).chain(
        path.strip_prefix("/dev/cu.")
            .map(|s| format!("/dev/tty.{s}")),
    ) {
        let c_name = CString::new(name).map_err(|_| Error::Port("PORT"))?;
        let mut pids = [0i32; 32];
        // SAFETY: libproc пишет не более переданного числа байт в массив pid_t.
        let bytes = unsafe {
            proc_listpidspath(
                1,
                0,
                c_name.as_ptr(),
                0,
                pids.as_mut_ptr().cast(),
                size_of_val(&pids) as i32,
            )
        };
        if bytes < 0 {
            return Err(Error::Port("PORT_CHECK"));
        }
        if pids
            .iter()
            .any(|&pid| pid != 0 && (!opened || pid as u32 != std::process::id()))
        {
            return Err(Error::Port("BUSY"));
        }
    }
    Ok(())
}

pub(super) struct Port {
    file: File,
    buffer: Vec<u8>,
}

fn open_error(e: io::Error) -> Error {
    Error::Port(match e.raw_os_error() {
        Some(libc::EBUSY | libc::EAGAIN) => "BUSY",
        Some(libc::ENOENT | libc::ENXIO) => "USB_CLOSED",
        _ => "PORT",
    })
}

impl Port {
    pub fn open(path: &str) -> Result<Self> {
        if !path.starts_with(PREFIX) || path[PREFIX.len()..].contains('/') {
            return Err(Error::Port("PORT"));
        }
        Self::open_serial(path)
    }

    pub(super) fn open_serial(path: &str) -> Result<Self> {
        #[cfg(target_os = "macos")]
        check_owner(path, false)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(path)
            .map_err(open_error)?;
        let fd = file.as_raw_fd();
        // SAFETY: file владеет fd во время ioctl и настройки termios.
        if unsafe { libc::ioctl(fd, libc::TIOCEXCL as _) } < 0 {
            return Err(open_error(io::Error::last_os_error()));
        }
        // Сразу отключаем эхо, до второй проверки владельца и ожидания приветствия.
        // SAFETY: tcgetattr инициализирует termios, указатели действуют до конца вызовов.
        unsafe {
            let mut attrs = std::mem::zeroed();
            if libc::tcgetattr(fd, &mut attrs) != 0 {
                return Err(open_error(io::Error::last_os_error()));
            }
            attrs.c_iflag = 0;
            attrs.c_oflag = 0;
            attrs.c_lflag = 0;
            attrs.c_cflag = libc::CLOCAL | libc::CREAD | libc::CS8 | libc::HUPCL;
            attrs.c_cc[libc::VMIN] = 1;
            attrs.c_cc[libc::VTIME] = 0;
            if libc::cfsetspeed(&mut attrs, libc::B115200) != 0
                || libc::tcsetattr(fd, libc::TCSAFLUSH, &attrs) != 0
            {
                return Err(open_error(io::Error::last_os_error()));
            }
        }
        #[cfg(target_os = "macos")]
        check_owner(path, true)?;
        Ok(Self {
            file,
            buffer: Vec::with_capacity(2 * super::protocol::BLOCK),
        })
    }

    fn wait(&self, events: i16, deadline: Instant) -> Result<()> {
        let mut p = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events,
            revents: 0,
        };
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            // SAFETY: p описывает один открытый дескриптор.
            let rc = unsafe { libc::poll(&mut p, 1, left.as_millis() as i32 + 1) };
            if rc > 0 && p.revents & events != 0 {
                return Ok(());
            }
            if rc == 0 {
                return Err(Error::Timeout);
            }
            if rc > 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return Err(Error::Port("USB_CLOSED"));
            }
        }
    }

    fn receive(&mut self, deadline: Instant) -> Result<()> {
        let mut buf = [0; super::protocol::BLOCK];
        loop {
            self.wait(libc::POLLIN, deadline)?;
            match self.file.read(&mut buf) {
                Ok(0) => return Err(Error::Port("USB_CLOSED")),
                Ok(n) => {
                    self.buffer.extend_from_slice(&buf[..n]);
                    return Ok(());
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => return Err(Error::Port("USB_CLOSED")),
            }
        }
    }
}

impl Port {
    fn read_line(&mut self, timeout: Duration, limit: usize) -> Result<String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(end) = self.buffer.iter().take(limit).position(|&b| b == b'\n') {
                let bytes: Vec<_> = self.buffer.drain(..=end).take(end).collect();
                if limit == 128 && !bytes.is_ascii() {
                    return Err(Error::Invalid("HEADER"));
                }
                return String::from_utf8(bytes).map_err(|_| Error::Invalid("HEADER"));
            }
            if self.buffer.len() >= limit {
                return Err(Error::Invalid("HEADER"));
            }
            self.receive(deadline)?;
        }
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        // BT17C ждёт снятия DTR после ошибки. На PTY остаётся HUPCL.
        #[cfg(target_os = "macos")]
        unsafe {
            // SAFETY: дескриптор ещё открыт, маска действует до возврата ioctl.
            let bits = libc::TIOCM_DTR as libc::c_int;
            libc::ioctl(self.file.as_raw_fd(), libc::TIOCMBIC as _, &bits);
        }
    }
}

impl Link for Port {
    fn send(&mut self, mut data: &[u8]) -> Result<()> {
        while !data.is_empty() {
            self.wait(libc::POLLOUT, Instant::now() + Duration::from_secs(15))?;
            match self.file.write(data) {
                Ok(0) => return Err(Error::Port("USB_CLOSED")),
                Ok(n) => data = &data[n..],
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => return Err(Error::Port("USB_CLOSED")),
            }
        }
        Ok(())
    }

    fn line(&mut self, timeout: Duration) -> Result<String> {
        self.read_line(timeout, 128)
    }

    fn greeting(&mut self, timeout: Duration) -> Result<String> {
        self.read_line(timeout, 512)
    }

    fn payload(&mut self, data: &mut [u8]) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.buffer.len() < data.len() {
            self.receive(deadline)?;
        }
        data.copy_from_slice(&self.buffer[..data.len()]);
        self.buffer.drain(..data.len());
        Ok(())
    }

    fn discard(&mut self) -> Result<()> {
        self.buffer.clear();
        let limit = Instant::now() + Duration::from_secs(2);
        loop {
            let quiet = Instant::now() + Duration::from_millis(200);
            match self.receive(quiet.min(limit)) {
                Err(Error::Timeout) if quiet <= limit => return Ok(()),
                Err(e) => return Err(e),
                Ok(()) => self.buffer.clear(),
            }
        }
    }
}
