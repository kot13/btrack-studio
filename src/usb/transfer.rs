use super::{Error, Link, Result, diagnostics::Job, protocol::*};
use std::time::{Duration, Instant};

pub fn reply(port: &mut impl Link, timeout: Duration) -> Result<String> {
    let line = port.line(timeout)?;
    if let Some(code) = line.strip_prefix("ERR ") {
        return Err(Error::Device(code.to_owned()));
    }
    Ok(line)
}

pub fn begin(port: &mut impl Link, size: usize) -> Result<u32> {
    port.send(format!("SEND {size}\n").as_bytes())?;
    let limit = Instant::now() + Duration::from_secs(120);
    loop {
        let line = reply(port, limit.saturating_duration_since(Instant::now()))?;
        if line != HELLO {
            return line
                .strip_prefix("READY ")
                .and_then(decimal)
                .ok_or(Error::Invalid("READY"));
        }
    }
}

pub fn abort(port: &mut impl Link) -> Result<()> {
    port.send(&request(b"ABRT", 0, 0))?;
    match reply(port, Duration::from_secs(4)) {
        Err(Error::Device(code)) if code == "ABORTED" => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(Error::Invalid("ABRT")),
    }
}

fn exchange<P: Link, T>(
    port: &mut P,
    job: &Job,
    mut frame: Vec<u8>,
    mut check: impl FnMut(&mut P, &str, &mut Vec<u8>) -> Result<T>,
) -> Result<T> {
    let put = frame.starts_with(b"PUT4");
    let offset = u32::from_le_bytes(frame[4..8].try_into().unwrap());
    let timeout = Duration::from_secs(if put { 10 } else { 4 });
    for attempt in 0..=3 {
        // Прерываем только на границе запроса. ABRT внутри PUT4 станет частью файла.
        job.check()?;
        if attempt > 0 {
            job.retry();
        }
        port.send(&frame)?;
        match reply(port, timeout).and_then(|line| check(port, &line, &mut frame)) {
            Err(e @ (Error::Timeout | Error::Invalid(_))) => {
                port.discard()?;
                if attempt == 3 {
                    let op = if put { "PUT4" } else { "GET2" };
                    return Err(Error::Exhausted(format!(
                        "{op} на смещении {offset}, исчерпаны 3 повтора. {}",
                        e.message()
                    )));
                }
            }
            result => return result,
        }
    }
    unreachable!()
}

pub fn put(
    port: &mut impl Link,
    job: &Job,
    size: usize,
    group: Group<'_>,
) -> Result<Option<Storage>> {
    let mut mask = group.full;
    exchange(port, job, group.encode(mask), |_, line, frame| {
        let previous = mask;
        let result = group.confirm(line, size, &mut mask);
        if mask != previous {
            *frame = group.encode(mask);
        }
        result
    })
}

pub fn get(port: &mut impl Link, job: &Job, offset: usize, data: &mut [u8]) -> Result<()> {
    let len = data.len();
    let frame = request(b"GET2", offset, len);
    exchange(port, job, frame.to_vec(), |port, line, _| {
        let prefix = format!("DATA {offset} {len} ");
        let checksum = line.strip_prefix(&prefix).ok_or(Error::Invalid("DATA"))?;
        port.payload(data)?;
        if checksum != format!("{:08X}", crc32fast::hash(data)) {
            return Err(Error::Invalid("CRC"));
        }
        Ok(())
    })
}

pub fn finish(port: &mut impl Link, size: usize) -> Result<u32> {
    port.send(&request(b"END2", size, 0))?;
    done(&reply(port, Duration::from_secs(15))?)
}
