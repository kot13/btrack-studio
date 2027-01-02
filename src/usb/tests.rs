use super::{diagnostics::*, protocol::*, *};
use std::collections::VecDeque;
use std::time::Duration;

#[cfg(target_os = "macos")]
mod pty;
mod upload;

#[cfg(target_os = "macos")]
#[test]
#[ignore = "Требуется BTrack и явно выбранный BTRACK_PROBE_PORT"]
fn read_device_greeting() {
    let path = std::env::var("BTRACK_PROBE_PORT").expect("Укажите порт BTrack");
    let mut port = device::Port::open(&path).unwrap();
    let firmware = identify(&mut port).unwrap();
    println!("{path} · {firmware}");
}

fn sample() -> Vec<u8> {
    let mut group = Vec::new();
    for i in 0..4 {
        group.extend(vec![i; BLOCK]);
    }
    group.extend(b"123456789");
    group
}

fn vector() -> serde_json::Value {
    serde_json::from_str(include_str!("../../tests/bt17a/protocol-7.json")).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn protocol_7() {
    let v = vector();
    assert_eq!(HELLO, v["hello"]);
    let data = sample();
    let size = data.len();
    assert_eq!(format!("SEND {size}"), v["send"]);
    assert_eq!(crc32fast::hash(b"123456789"), 0xcbf43926);
    let first = Group::new(0, &data[..GROUP]);
    let frame = first.encode(15);
    assert_eq!(hex(&frame[..32]), v["put4_hex"]);
    assert_eq!(frame[32..], data[..GROUP]);
    let retry = first.encode(2);
    assert_eq!(hex(&retry[..32]), v["retry_hex"]);
    assert_eq!(retry[32..], data[BLOCK..2 * BLOCK]);
    let tail = Group::new(GROUP, &data[GROUP..]).encode(1);
    assert_eq!(hex(&tail[..32]), v["tail_hex"]);
    assert_eq!(&tail[32..], b"123456789");
    assert_eq!(hex(&request(b"GET2", GROUP, 9)), v["get2_tail_hex"]);
    assert_eq!(hex(&request(b"END2", size, 0)), v["end2_hex"]);
    assert_eq!(hex(&request(b"ABRT", 0, 0)), v["abrt_hex"]);
    assert_eq!(format!("DONE {:08X}", crc32fast::hash(&data)), v["done"]);
}

#[test]
fn python_generator() {
    let mut hash = crc32fast::Hasher::new();
    let mut group = vec![0; GROUP];
    for offset in (0..256 * MIB).step_by(GROUP) {
        generate(offset, &mut group);
        hash.update(&group);
        if offset + GROUP == MIB {
            assert_eq!(hash.clone().finalize(), 0x2c77e7f5);
        }
    }
    assert_eq!(hash.finalize(), 0xea45272f);
}

#[derive(Default)]
struct Script {
    replies: VecDeque<Result<String>>,
    frames: Vec<Vec<u8>>,
    drains: usize,
}

impl Script {
    fn new(lines: &[&str]) -> Self {
        Self {
            replies: lines.iter().map(|s| Ok(s.to_string())).collect(),
            ..Default::default()
        }
    }
}
impl Link for Script {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        self.frames.push(data.to_vec());
        Ok(())
    }
    fn line(&mut self, _: Duration) -> Result<String> {
        self.replies.pop_front().unwrap_or(Err(Error::Timeout))
    }
    fn payload(&mut self, data: &mut [u8]) -> Result<()> {
        data.copy_from_slice(b"123456789");
        Ok(())
    }
    fn discard(&mut self) -> Result<()> {
        self.drains += 1;
        Ok(())
    }
}

fn tail_test(port: &mut Script, job: &Job) -> std::result::Result<Report, String> {
    diagnose(port, job, 9, |_, data| data.copy_from_slice(b"123456789"))
}

#[test]
fn no_commands_without_exact_hello() {
    for s in ["BT15B READY", "BT17A.1/6", "BT17A.1/7 ", "BT17A.1/7\r", ""] {
        let mut port = Script::new(&[s]);
        assert!(identify(&mut port).is_err());
        assert!(port.frames.is_empty());
    }
}

const STORED: &str = "STORED 9 985E37D1 11 22 33 44";
const DATA: &str = "DATA 0 9 CBF43926";

#[test]
fn only_done_and_three_matching_crcs_mean_success() {
    for done in [
        "DONE CBF43926",
        "DONE 00000000",
        "",
        "DONE CBF43926 ",
        "ERR SD_CLEANUP",
    ] {
        let mut port = Script::new(&[HELLO, "READY 1000", STORED, DATA, done]);
        let result = tail_test(&mut port, &Job::default());
        if done == "DONE CBF43926" {
            let r = result.unwrap();
            assert!(r.write >= Duration::from_micros(1000));
            assert_eq!(r.sd.total_us, 44);
            assert_eq!(r.read_retries + r.write_retries, 0);
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.contains("не подтверждено"), done != "DONE 00000000");
        }
    }
}

#[test]
fn wrong_offsets_sizes_and_crc_are_retried() {
    let mut port = Script::new(&[
        "READY 0",
        "ACK 9 985E37D1",
        "STORED 8 985E37D1 1 2 3 4",
        STORED,
        "DATA 1 9 CBF43926",
        "DATA 0 8 CBF43926",
        "DATA 0 9 00000000",
        DATA,
        "DONE CBF43926",
    ]);
    let r = tail_test(&mut port, &Job::default()).unwrap();
    assert_eq!((r.write_retries, r.read_retries, port.drains), (2, 3, 5));
}

#[test]
fn exhausted_retries_abort_once() {
    let mut port = Script::new(&[
        "READY 0",
        "NAK HEADER",
        "NAK 0 1 CRC",
        "NAK 0 1 SHORT",
        "NAK 0 1 CRC",
        "ERR ABORTED",
    ]);
    let err = tail_test(&mut port, &Job::default()).unwrap_err();
    assert!(
        err.contains("PUT4") && err.contains("смещении 0") && err.contains("CRC"),
        "{err}"
    );
    assert_eq!(port.drains, 4);
    assert_eq!(port.frames.len(), 6);
    assert_eq!(hex(&port.frames[5]), vector()["abrt_hex"]);
}

#[test]
fn device_errors_do_not_start_another_request() {
    for code in [
        "FILE_EXISTS",
        "NO_SPACE",
        "SD_PREALLOC",
        "SD_WRITE",
        "SD_READ",
        "SD_SYNC",
        "SD_CLEANUP",
    ] {
        let mut port = Script::new(&[&format!("ERR {code}")]);
        assert!(
            tail_test(&mut port, &Job::default())
                .unwrap_err()
                .contains(code)
        );
        assert_eq!(port.frames.len(), 1);
    }
}

pub(crate) fn test_connection() -> (Connection, mpsc::Sender<Event>) {
    let (tx, events) = mpsc::channel();
    (
        Connection {
            requests: mpsc::channel().0,
            events,
        },
        tx,
    )
}

pub(crate) fn slow_report() -> Report {
    let mut port = Script::new(&["READY 1000", STORED, DATA, "DONE CBF43926"]);
    let mut report = tail_test(&mut port, &Job::default()).unwrap();
    report.size = 256 * MIB;
    report.write = Duration::from_secs(60);
    report
}

#[test]
fn throughput_is_decimal_and_independent_of_integrity() {
    let mut r = slow_report();
    assert!(r.slow());
    assert_eq!(speed(r.size, r.write), 268.435456 / 60.);
    r.write = Duration::from_secs_f64(53.6870912);
    assert!(!r.slow());
    r.size = MIB;
    assert!(!r.slow());
}

#[test]
fn cancel_does_not_claim_unconfirmed_cleanup() {
    let job = Job::default();
    let mut port = Script::new(&["READY 1", "ERR SD_CLEANUP"]);
    let err = diagnose(&mut port, &job, 1, |_, _| {
        job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    })
    .unwrap_err();
    assert_eq!(port.frames.len(), 2);
    assert_eq!(hex(&port.frames[1]), vector()["abrt_hex"]);
    assert!(err.contains("SD_CLEANUP") && err.contains("не подтверждено"));
}

#[test]
fn lost_done_is_not_replayed() {
    let mut port = Script::new(&["READY 1", STORED, DATA]);
    let err = tail_test(&mut port, &Job::default()).unwrap_err();
    assert!(err.contains("TIMEOUT") && err.contains("не подтверждено"));
    assert_eq!(port.frames.len(), 4);
    assert!(port.frames[3].starts_with(b"END2"));
}

#[test]
fn device_panel_recognizes_upload_firmware_without_commands() {
    for (lines, expected) in [
        (vec!["LIB Треки", "BT17C run=0", "BT17C/1 READY"], "BT17C/1"),
        (vec!["BT17B/1"], "BT17B/1"),
    ] {
        let mut port = Script::new(&lines);
        let (tx, rx) = mpsc::channel();
        serve(&mut port, mpsc::channel().1, &tx).unwrap();
        assert!(matches!(rx.try_recv(),Ok(Event::UploadAvailable(v)) if v==expected));
        assert!(port.frames.is_empty());
    }
    for code in ["PLAYER_BUSY", "UNSAVED", "SD_INIT"] {
        let mut port = Script::new(&[&format!("BT17C/1 {code}")]);
        let error = serve(&mut port, mpsc::channel().1, &mpsc::channel().0).unwrap_err();
        assert!(error.contains(code));
        assert!(!error.contains("BT17A"));
        assert!(port.frames.is_empty());
    }
}
