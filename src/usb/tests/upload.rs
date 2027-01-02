use super::*;
use crate::{
    Library, Progress, media,
    usb::upload::{State, Upload},
};
use manifest::Manifest;
use serde_json::{Value, json};
use std::fs;
use std::time::Instant;

pub(super) fn vector() -> Value {
    serde_json::from_str(include_str!("../../../tests/bt17b/protocol-1.json")).unwrap()
}

pub(super) fn tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("BTRACK");
    fs::create_dir_all(tree.join("playlists")).unwrap();
    fs::write(
        tree.join("playlists/live.json"),
        json!({"title":"Сет","auto":true,"tracks":["0001","0002","0001"]}).to_string(),
    )
    .unwrap();
    for (id, frames) in [(1, 70000), (2, 17)] {
        let folder = tree.join(format!("library/{id:04}"));
        fs::create_dir_all(&folder).unwrap();
        let mut wav = hound::WavWriter::create(folder.join("audio.wav"), media::spec(2)).unwrap();
        for _ in 0..frames * 2 {
            wav.write_sample(id as i16 * 257).unwrap();
        }
        wav.finalize().unwrap();
        fs::write(folder.join("track.json"),json!({"id":format!("{id:04}"),"title":format!("Песня {id:04}"),"channels":["L","R"],"routes":[65,130]}).to_string()).unwrap();
    }
    dir
}

pub(super) fn fixture(set: bool) -> Manifest {
    Manifest::read(tree(), set, &Progress::default(), &Job::default()).unwrap()
}

#[test]
fn handshake_requires_exact_idle_player() {
    for s in [
        "BT17C/1 READY ",
        "BT17C/1 READY\r",
        "BT17C/2 READY",
        "BT17B/1X",
        "BT15B READY",
        "BT17C/1 PLAYING",
        "BT17C/1 PAUSED",
        "BT17A.1/7",
    ] {
        let mut port = Script::new(&[s]);
        assert!(session::handshake(&mut port, &Job::default(), false).is_err());
        assert!(port.frames.is_empty());
    }
    for code in ["PLAYER_BUSY", "UNSAVED", "SD_INIT"] {
        let mut port = Script::new(&[&format!("BT17C/1 {code}")]);
        assert!(
            matches!(session::handshake(&mut port,&Job::default(),false),Err(Error::Device(e)) if e==code)
        );
        assert!(port.frames.is_empty());
    }
    for probe in [false, true] {
        let mut port = Script::new(&[
            "SELECT Песня",
            "BT17C/1 READY",
            "BT17C/1 READY",
            "BT17C run=0",
            "BT17B/1",
        ]);
        assert_eq!(
            session::handshake(&mut port, &Job::default(), probe).unwrap(),
            "BT17C/1"
        );
        if probe {
            assert!(port.frames.is_empty());
        } else {
            assert_eq!(port.frames, [b"U"]);
        }
    }
    let mut port = Script::new(&["BT17C/1 READY", "ERR PLAYER_BUSY"]);
    assert!(session::handshake(&mut port, &Job::default(), false).is_err());
    assert_eq!(port.frames, [b"U"]);
}

const CARD: &str = "CARD 84 4096 1 1 1234ABCD T,P";

#[test]
fn python_keys_preview_and_space() {
    let v = vector();
    let export = fixture(true);
    let mut port = Script::new(&[
        "BT17B/1",
        "BT17B/1",
        CARD,
        "NEW T 0002",
        "NEW T 0003",
        "NEW P 0001",
        "ERR NO_SPACE",
    ]);
    let job = Job::default();
    let plan = session::plan(&mut port, &job, &export).unwrap();
    assert_eq!(plan.summary.bytes, 280044 + 112 + 105 * 2 + 62);
    assert_eq!(plan.summary.free_bytes, 84 * 4096);
    assert_eq!(port.frames.len(), 4);
    assert_eq!(port.frames[0], b"OPEN\n");
    for i in 0..3 {
        assert_eq!(
            port.frames[1 + i],
            format!("{}\n", v["items"][i]["plan"].as_str().unwrap()).as_bytes()
        );
    }
    assert!(session::send(&mut port, &job, &plan, |_| {}).is_err());
    assert_eq!(port.frames[4], b"BEGIN 1234ABCD 84\n");
    for bad in [
        "CARD 83 4096 1 1 1234ABCD T,P",
        "CARD 84 0 1 1 1234ABCD T,P",
        "CARD 84 4096 1 1 1234abcd T,P",
    ] {
        let mut port = Script::new(&["BT17B/1", bad, "NEW T 0002", "NEW T 0003", "NEW P 0001"]);
        assert!(session::plan(&mut port, &job, &export).is_err());
        assert!(!port.frames.iter().any(|b| b.starts_with(b"BEGIN")));
    }
}

#[test]
fn have_requires_matching_crc_and_done() {
    let export = fixture(false);
    let job = Job::default();
    for last in ["DONE", "DONE 0", "ERR SD_READ"] {
        let mut port = Script::new(&[
            "BT17B/1",
            "CARD 0 4096 2 0 1234ABCD T,P",
            "HAVE T 0002 280044 BB12D686 105 5DA97DC4",
            last,
        ]);
        let plan = session::plan(&mut port, &job, &export).unwrap();
        assert_eq!((plan.summary.have, plan.summary.bytes), (1, 0));
        assert_eq!(
            session::send(&mut port, &job, &plan, |_| {}).is_ok(),
            last == "DONE"
        );
        assert_eq!(port.frames.len(), 3);
        assert_eq!(port.frames[2], b"END\n");
    }
    let mut port = Script::new(&["BT17B/1", CARD, "HAVE T 0002 280044 BB12D686 105 5DA97DC5"]);
    assert!(matches!(
        session::plan(&mut port, &job, &export),
        Err(Error::Invalid("HAVE"))
    ));
}

#[test]
fn reject_invalid_audio_and_metadata() {
    for (file, bytes) in [
        ("audio.wav", "RIFF"),
        ("track.json", "{}"),
        ("track.json", "{"),
    ] {
        let dir = tree();
        fs::write(dir.path().join("BTRACK/library/0001").join(file), bytes).unwrap();
        assert!(Manifest::read(dir, false, &Progress::default(), &Job::default()).is_err());
    }
}

#[test]
fn identical_sources_use_ordinal_and_changes_get_new_keys() {
    let dir = tree();
    let lib = dir.path().join("BTRACK/library");
    fs::copy(lib.join("0001/audio.wav"), lib.join("0002/audio.wav")).unwrap();
    let meta = fs::read_to_string(lib.join("0001/track.json")).unwrap();
    fs::write(
        lib.join("0002/track.json"),
        meta.replacen("0001", "0002", 1),
    )
    .unwrap();
    let export = Manifest::read(dir, true, &Progress::default(), &Job::default()).unwrap();
    assert_eq!(export.songs.len(), 2);
    assert_ne!(export.songs[0].key, export.songs[1].key);
    let dir = tree();
    fs::write(
        dir.path().join("BTRACK/library/0001/track.json"),
        meta.replace("Песня", "Другая"),
    )
    .unwrap();
    let changed = Manifest::read(dir, false, &Progress::default(), &Job::default()).unwrap();
    assert_ne!(export.songs[0].key, changed.songs[0].key);
}

#[test]
fn selective_retry_and_abort_after_exhaustion() {
    let job = Job::default();
    let export = fixture(false);
    let mut port = Script::new(&[
        "BT17B/1",
        CARD,
        "NEW T 0002",
        "GO",
        "READY 0",
        "NAK 0 2 CRC",
        "NAK 0 2 CRC",
        "NAK 0 2 CRC",
        "NAK 0 2 CRC",
        "ERR ABORTED",
    ]);
    let plan = session::plan(&mut port, &job, &export).unwrap();
    assert!(matches!(
        session::send(&mut port, &job, &plan, |_| {}),
        Err(Error::Exhausted(_))
    ));
    assert_eq!(port.frames[4].len(), GROUP + 32);
    assert_eq!(port.frames[5].len(), BLOCK + 32);
    assert_eq!(port.frames.last().unwrap(), &request(b"ABRT", 0, 0));
}

fn studio() -> (tempfile::TempDir, Library) {
    let dir = tree();
    let (mut song, _) = media::import(
        dir.path(),
        &dir.path().join("BTRACK/library/0001/audio.wav"),
        7,
        &Progress::default(),
    )
    .unwrap();
    song.mix.channels[crate::project::CLICK].muted = false;
    let mut lib = Library {
        songs: vec![song],
        ..Default::default()
    };
    lib.playlists[0].order = vec![0, 0];
    lib.playlists[0].auto = true;
    (dir, lib)
}

fn wait_for(upload: &Upload, predicate: impl Fn(&State) -> bool) -> State {
    let start = Instant::now();
    loop {
        let state = upload.state();
        if predicate(&state) {
            return state;
        }
        if let State::Failed(reason, _) = state
            && start.elapsed() > Duration::from_secs(1)
        {
            panic!("{reason}");
        }
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "Нет ожидаемого состояния загрузки"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn choose_only_compatible_ports_and_cancel_preview() {
    let (dir, lib) = studio();
    let mut upload = Upload::with_ports(
        dir.path().into(),
        lib,
        false,
        "Песня".into(),
        || Ok(vec!["A".into(), "B".into(), "C".into()]),
        |path| {
            Ok(Script::new(match path {
                "B" => &["BT15B READY"],
                _ => &["BT17B/1", "CARD 128 4096 1 1 1234ABCD T,P", "NEW T 0002"],
            }))
        },
    );
    let State::Choose(ports, choose) = wait_for(&upload, |s| matches!(s, State::Choose(..))) else {
        unreachable!()
    };
    assert_eq!(ports, ["A", "C"]);
    choose.send("C".into()).unwrap();
    let State::Ready(path, _, confirm) = wait_for(&upload, |s| matches!(s, State::Ready(..)))
    else {
        unreachable!()
    };
    assert_eq!(path, "C");
    upload.cancel(true);
    let start = Instant::now();
    while !upload.finished() {
        assert!(start.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(confirm.send(()).is_err());
}

#[cfg(target_os = "macos")]
mod firmware {
    use super::*;
    use crate::usb::device::Port;
    use std::{
        io::Write,
        path::Path,
        process::{Child, Command},
        sync::atomic::Ordering,
    };

    #[test]
    fn long_player_status_and_utf8_over_pty() {
        let (mut master, slave, path) = pty::pair();
        drop(slave);
        let mut port = Port::open_serial(&path).unwrap();
        writeln!(
            master,
            "SELECT {}\nBT17C/1 READY\nBT17B/1",
            "Песня".repeat(30)
        )
        .unwrap();
        assert_eq!(
            session::handshake(&mut port, &Job::default(), false).unwrap(),
            "BT17C/1"
        );
    }

    struct Board {
        child: Child,
        port: Port,
        commands: Vec<String>,
        fault: &'static str,
    }

    impl Board {
        fn open(binary: &Path, card: &Path, fault: &'static str) -> Self {
            let (master, slave, path) = pty::pair();
            drop(slave);
            let port = Port::open_serial(&path).unwrap();
            let child = Command::new(binary)
                .arg("0")
                .stdin(master)
                .current_dir(card)
                .env(fault, "1")
                .spawn()
                .unwrap();
            Self {
                child,
                port,
                commands: vec![],
                fault,
            }
        }
    }

    impl Drop for Board {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    impl Link for Board {
        fn send(&mut self, data: &[u8]) -> Result<()> {
            if data.starts_with(b"PUT4") {
                if self.fault == "CORRUPT" {
                    self.fault = "TEST";
                    let mut frame = data.to_vec();
                    frame[32 + BLOCK] ^= 1;
                    return self.port.send(&frame);
                }
            } else if !data.starts_with(b"GET2") && !data.starts_with(b"END2") {
                self.commands
                    .push(String::from_utf8_lossy(data).trim_end().to_owned());
            }
            self.port.send(data)
        }
        fn greeting(&mut self, t: Duration) -> Result<String> {
            self.port.greeting(t)
        }
        fn line(&mut self, t: Duration) -> Result<String> {
            let line = self.port.line(t)?;
            if self.fault == "LOST_SAVED" && line.starts_with("SAVED ") {
                self.child.kill().unwrap();
                return Err(Error::Port("USB_CLOSED"));
            }
            if self.fault == "DISCONNECT" && line.starts_with("ACK ") {
                self.child.kill().unwrap();
                self.child.wait().unwrap();
            }
            if self.fault == "BAD_CHECKED" && line.starts_with("CHECKED ") {
                return Ok("CHECKED DEADBEEF".into());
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

    fn card() -> tempfile::TempDir {
        let d = tree();
        let tree = d.path().join("BTRACK");
        fs::remove_dir_all(tree.join("library/0002")).unwrap();
        fs::write(tree.join("settings.json"), r#"{"start":"0001"}"#).unwrap();
        fs::write(tree.join("library/0001/mix0.bin"), b"keep").unwrap();
        fs::write(
            tree.join("playlists/live.json"),
            r#"{"title":"old","auto":false,"tracks":["0001"]}"#,
        )
        .unwrap();
        d
    }

    #[test]
    #[ignore = "Нужны BTRACK_REPO на dd8ed46 и C++17 для виртуальной Teensy"]
    fn bt17bc() {
        let repo = std::env::var_os("BTRACK_REPO").unwrap();
        let work = tempfile::tempdir().unwrap();
        let build = |version: &str| {
            let binary = work.path().join(version);
            assert!(
                Command::new("clang++")
                    .current_dir(&repo)
                    .args([
                        "-std=c++17",
                        "-O2",
                        "-Itests/bt17a",
                        &format!("tests/{version}/device.cpp"),
                        "-o"
                    ])
                    .arg(&binary)
                    .status()
                    .unwrap()
                    .success()
            );
            binary
        };
        let b = build("bt17b");
        let c = build("bt17c");
        // Полный путь от снимка Studio до реального обработчика прошивки.
        // Теряем SAVED и убираем рабочую копию на Mac до повторного PLAN.
        let (source, lib) = studio();
        let card_dir = card();
        let root = card_dir.path().to_owned();
        let binary = c.clone();
        let first = std::sync::atomic::AtomicBool::new(true);
        let upload = Upload::with_ports(
            source.path().into(),
            lib,
            true,
            "Основной сет".into(),
            || Ok(vec!["PTY".into()]),
            move |_| {
                Ok(Board::open(
                    &binary,
                    &root,
                    if first.swap(false, Ordering::Relaxed) {
                        "LOST_SAVED"
                    } else {
                        "TEST"
                    },
                ))
            },
        );
        let State::Ready(_, summary, confirm) =
            wait_for(&upload, |s| matches!(s, State::Ready(..)))
        else {
            unreachable!()
        };
        assert_eq!((summary.new_tracks, summary.new_lists), (1, 1));
        assert!(!card_dir.path().join("BT17B").exists());
        confirm.send(()).unwrap();
        let State::Failed(reason, retry) = wait_for(&upload, |s| matches!(s, State::Failed(..)))
        else {
            unreachable!()
        };
        assert!(reason.contains("SAVED"));
        fs::remove_file(source.path().join("song-7/mix.wav")).unwrap();
        retry.send(()).unwrap();
        let State::Ready(_, summary, resume) = wait_for(&upload, |s| matches!(s, State::Ready(..)))
        else {
            unreachable!()
        };
        assert_eq!(
            (summary.have, summary.new_tracks, summary.new_lists),
            (1, 0, 1)
        );
        assert!(confirm.send(()).is_err());
        resume.send(()).unwrap();
        let State::Done(_, stats) = wait_for(&upload, |s| matches!(s, State::Done(..))) else {
            unreachable!()
        };
        assert_eq!(stats.saved, ["P 0001"]);
        let list: Value = serde_json::from_slice(
            &fs::read(card_dir.path().join("BTRACK/playlists/usb0001.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(list["tracks"], json!(["0002", "0002"]));
        assert_eq!(list["auto"], true);
        let dir = card();
        let root = dir.path();
        let job = Job::default();
        for (flag, reason) in [
            ("PLAY", "PLAYER_BUSY"),
            ("PAUSE", "PLAYER_BUSY"),
            ("DIRTY", "UNSAVED"),
            ("NO_SD", "SD_INIT"),
        ] {
            let mut board = Board::open(&c, root, flag);
            assert!(
                matches!(session::handshake(&mut board,&job,false),Err(Error::Device(code)) if code==reason)
            );
            assert!(board.commands.is_empty());
        }
        let export = fixture(true);
        let v = vector();
        for (binary, fault) in [(&c, "CORRUPT"), (&b, "TEST")] {
            let mut board = Board::open(binary, root, fault);
            let job = Job::default();
            let plan = session::plan(&mut board, &job, &export).unwrap();
            assert!(!board.commands.iter().any(|s| s.starts_with("BEGIN")));
            let stats = session::send(&mut board, &job, &plan, |_| {}).unwrap();
            assert_eq!(stats.written, plan.summary.bytes);
            assert_eq!(stats.verified, plan.summary.bytes);
            if binary == &c {
                assert_eq!(&board.commands[0..2], ["U", "OPEN"]);
                assert_eq!(stats.saved, ["T 0002", "T 0003", "P 0001"]);
                assert_eq!(stats.retries, 1);
                for i in 0..3 {
                    assert!(board.commands.iter().any(|s| s == &v["items"][i]["put"]));
                }
                // Запрос состояния — только в стенде после полного DONE.
                board.port.send(b"?").unwrap();
                assert_eq!(
                    board.port.line(Duration::from_secs(2)).unwrap(),
                    "STATUS 3 2 0 0001 0 1 0"
                );
            } else {
                assert_eq!(board.commands[0], "OPEN");
                assert_eq!(plan.summary.have, 2);
                assert_eq!(stats.written, 0);
                assert_eq!(board.commands.len(), 5);
            }
            assert_eq!(board.commands.last().unwrap(), "END");
        }
        let tree = root.join("BTRACK");
        assert_eq!(
            serde_json::from_slice::<Value>(
                &fs::read(tree.join("playlists/usb0001.json")).unwrap()
            )
            .unwrap(),
            v["items"][2]["json"]
        );
        assert_eq!(
            fs::read(tree.join("library/0001/mix0.bin")).unwrap(),
            b"keep"
        );
        assert_eq!(
            fs::read_to_string(tree.join("settings.json")).unwrap(),
            r#"{"start":"0001"}"#
        );
        for fault in [
            "CANCEL",
            "LOST_SAVED",
            "DISCONNECT",
            "BAD_CHECKED",
            "FAIL_RECEIPT",
            "NO_EXTENT",
            "SHORT_WRITE",
            "TEST",
        ] {
            let dir = card();
            let root = dir.path();
            let export = fixture(false);
            let mut board = Board::open(&b, root, fault);
            let job = Job::default();
            let plan = session::plan(&mut board, &job, &export).unwrap();
            let result = session::send(&mut board, &job, &plan, |s| {
                if fault == "CANCEL" && s.written >= GROUP {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            });
            assert_eq!(result.is_ok(), fault == "TEST", "{fault} {result:?}");
            if fault == "CANCEL" {
                assert!(matches!(result, Err(Error::Cancelled)));
                assert!(board.commands.last().unwrap().starts_with("ABRT"));
            }
            if fault == "BAD_CHECKED" {
                assert!(!board.commands.iter().any(|s| s == "META"));
            }
            drop(board);
            let mut board = Board::open(&c, root, "TEST");
            let job = Job::default();
            let plan = session::plan(&mut board, &job, &export).unwrap();
            assert_eq!(
                plan.summary.have,
                usize::from(matches!(fault, "TEST" | "LOST_SAVED" | "FAIL_RECEIPT")),
                "{fault}"
            );
            session::send(&mut board, &job, &plan, |_| {}).unwrap();
            assert_eq!(
                fs::read_dir(root.join("BTRACK/library")).unwrap().count(),
                2
            );
            assert!(!root.join("BT17B/PENDING.BIN").exists());
        }
    }
}
