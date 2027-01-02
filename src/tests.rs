use super::*;
use crate::project::{CLICK, Mix, Playlist, SOURCE};
use std::fs;

#[test]
fn finder_paths_preserve_special_characters() {
    let path = std::env::temp_dir().join("Проба #1 + 100%.wav");
    let url = url::Url::from_file_path(&path).unwrap();
    assert_eq!(local_file(url.as_str()), Some(path));
    assert_eq!(local_file("https://example.org/song.mp3"), None);
    assert_eq!(local_file("bad url"), None);
}

#[test]
fn library_pcm_blocks_preserve_samples_and_reject_truncation() -> Result<()> {
    let (temp, mut song, _) = source();
    let dir = song.path(temp.path());
    song.frames = 32769;
    song.stems = true;
    let path = dir.join("stems.wav");
    let mut mix = hound::WavWriter::create(dir.join("mix.wav"), media::spec(2))?;
    let mut stems = hound::WavWriter::create(&path, media::spec(8))?;
    let channels = [i16::MIN, -32011, -42, -1, 0, 1, 42, i16::MAX];
    for frame in 0..song.frames {
        mix.write_sample(frame as i16)?;
        mix.write_sample(-1i16)?;
        for &value in &channels {
            stems.write_sample(value.wrapping_add(frame as i16))?;
        }
    }
    mix.finalize()?;
    stems.finalize()?;
    let audio = Audio::load(temp.path(), &song)?;
    for frame in 0..song.frames {
        assert_eq!(
            audio.original[frame],
            [frame as i16 as f32 / 32768., -1. / 32768.]
        );
        assert_eq!(
            audio.stems[frame],
            channels.map(|v| v.wrapping_add(frame as i16) as f32 / btrack_stems::PCM_SCALE)
        );
    }
    assert_eq!(audio.peaks[SOURCE].last(), Some(&1.));
    let file = fs::OpenOptions::new().write(true).open(path)?;
    file.set_len(file.metadata()?.len() - 1)?;
    assert!(Audio::load(temp.path(), &song).is_err());
    Ok(())
}

#[test]
fn import_mono_48khz_pcm24() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let file = temp.path().join("mono.wav");
    let spec = hound::WavSpec {
        sample_rate: 48000,
        bits_per_sample: 24,
        ..media::spec(1)
    };
    let mut w = hound::WavWriter::create(&file, spec)?;
    for _ in 0..4800 {
        w.write_sample(1_i32 << 21)?;
    }
    w.finalize()?;
    let (song, a) = media::import(temp.path(), &file, 1, &Progress::default())?;
    assert_eq!(song.frames, RATE / 10);
    assert!(a.original.iter().all(|f| *f == [0.25; 2]));
    assert_eq!(Audio::load(temp.path(), &song)?.original, a.original);
    Ok(())
}

#[test]
fn muted_track_keeps_pcm_without_routing() -> Result<()> {
    let (temp, mut song, _) = source();
    song.mix.channels[SOURCE].muted = true;
    song.mix.channels[CLICK].muted = false;
    let lib = Library {
        songs: vec![song],
        ..Default::default()
    };
    export::card(temp.path(), temp.path(), &lib, false, &Progress::default())?;
    let track = temp.path().join("BTRACK/library/0001");
    let json: serde_json::Value = serde_json::from_slice(&fs::read(track.join("track.json"))?)?;
    assert_eq!(json["routes"], serde_json::json!([0, 0, 192]));
    let mut r = hound::WavReader::open(track.join("audio.wav"))?;
    assert_eq!(r.samples::<i16>().next().unwrap()?, 1500);
    Ok(())
}

#[test]
#[ignore = "Requires a system audio output"]
fn system_output_advances() -> Result<()> {
    let audio = Arc::new(Audio::new(vec![[0.; 2]; RATE * 8], vec![]));
    let p = Player::start(audio, RenderMix::new(Mix::default(), Monitor::default()), 0)?;
    for target in [0, RATE * 4] {
        p.seek(target);
        let start = Instant::now();
        while p.position() <= target && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!p.failed() && p.position() > target);
        assert_eq!(p.peaks(), [0.; 7]);
    }
    Ok(())
}

fn source() -> (tempfile::TempDir, Song, Audio) {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("Песня.wav");
    let mut w = hound::WavWriter::create(&file, media::spec(2)).unwrap();
    for _ in 0..2048 {
        w.write_sample(1500i16).unwrap();
        w.write_sample(-800i16).unwrap()
    }
    w.finalize().unwrap();
    let (song, a) = media::import(temp.path(), &file, 1, &Progress::default()).unwrap();
    fs::remove_file(file).unwrap();
    (temp, song, a)
}

#[test]
fn repeated_song_and_click() {
    let (temp, mut song, _) = source();
    song.mix.channels[CLICK].muted = false;
    let root = temp.path();
    let file = song.path(root).join("mix.wav");
    let (second, _) = media::import(root, &file, 2, &Progress::default()).unwrap();
    let lib = Library {
        songs: vec![song, second],
        playlists: vec![
            Playlist {
                title: "Утро".into(),
                order: vec![1],
                auto: false,
            },
            Playlist {
                title: "Вечер".into(),
                order: vec![0, 1, 0],
                auto: true,
            },
        ],
        selected: 0,
        active: 1,
    };
    lib.save(root).unwrap();
    let restored = Library::open(root).unwrap();
    export::card(root, root, &restored, true, &Progress::default()).unwrap();
    let card = root.join("BTRACK");
    let json = |name: &str| {
        serde_json::from_slice::<serde_json::Value>(&fs::read(card.join(name)).unwrap()).unwrap()
    };
    let playlist = json("playlists/live.json");
    assert_eq!(playlist["title"], "Вечер");
    assert_eq!(
        playlist["tracks"],
        serde_json::json!(["0001", "0002", "0001"])
    );
    assert_eq!(playlist["auto"], true);
    assert_eq!(fs::read_dir(card.join("library")).unwrap().count(), 2);
    assert_eq!(
        json("library/0001/track.json")["routes"],
        serde_json::json!([65, 130, 192])
    );
    assert_eq!(
        json("library/0002/track.json")["routes"],
        serde_json::json!([65, 130])
    );
    let mut r = hound::WavReader::open(card.join("library/0001/audio.wav")).unwrap();
    assert_eq!(r.duration(), 2048);
    assert_eq!(r.spec(), media::spec(3));
    let samples = r.samples::<i16>().collect::<Result<Vec<_>, _>>().unwrap();
    assert!(samples.chunks_exact(3).all(|p| p[..2] == [1500, -800]));
    assert!(samples.chunks_exact(3).any(|p| p[2] != 0));
    assert!(export::card(root, root, &restored, true, &Progress::default()).is_err());
}
#[test]
fn dry_mix_and_headphones_are_separate() {
    let a = Audio::new(
        vec![[0.8; 2]; 2048],
        vec![[0.3, 0.3, 0.1, 0.1, 0.05, 0.05, 0.02, 0.02]; 2048],
    );
    let mut mix = Mix::default();
    let render = |mix, bus| {
        RenderMix::new(
            mix,
            Monitor {
                bus,
                ..Default::default()
            },
        )
        .sample(&a, 12, &mut [0.; 7])[0]
    };
    assert!((render(mix, 0) - 0.17).abs() < 0.0001);
    assert!((render(mix, 4) - 0.235).abs() < 0.0001);
    mix.channels[CLICK].muted = false;
    assert!((render(mix, 0) - 0.17).abs() < 0.0001);
    assert!((render(mix, 4) - 0.235).abs() > 0.0001);
    mix.channels[1].muted = true;
    assert_eq!(render(mix, 1), 0.);
    assert_eq!(mix.channels[1].routes(), [0, 0]);
}
#[test]
fn stereo_export_excludes_click_and_refuses_overwrite() {
    let (temp, mut song, a) = source();
    song.mix.channels[CLICK].muted = false;
    let path = temp.path().join("test.wav");
    export::stereo(&path, &song, &a, &Progress::default()).unwrap();
    assert!(export::stereo(&path, &song, &a, &Progress::default()).is_err());
    let mut r = hound::WavReader::open(path).unwrap();
    assert!(
        r.samples::<i16>()
            .enumerate()
            .all(|(i, x)| x.unwrap() == [1500, -800][i % 2])
    );
    song.mix.channels[SOURCE].muted = true;
    assert!(
        export::stereo(
            &temp.path().join("empty.wav"),
            &song,
            &a,
            &Progress::default()
        )
        .is_err()
    );
}
#[test]
fn clicks_follow_fractional_bpm() {
    let mut mix = Mix {
        bpm: 105.25,
        first: 73,
        ..Default::default()
    };
    mix.channels[CLICK].muted = false;
    let r = RenderMix::new(mix, Monitor::default());
    let last = mix.first + (450. * 60. * RATE as f64 / mix.bpm).round() as usize;
    assert_eq!(r.tick(mix.first - 1), 0.);
    assert_eq!(r.tick(last - 1), 0.);
    assert_ne!(r.tick(last + 1), 0.);
}
#[test]
fn estimates_pulse() {
    let mut data = vec![[0., 0.]; RATE * 12];
    for i in 0..20 {
        data[i * RATE * 60 / 105] = [1.; 2]
    }
    let bpm = tempo::estimate(&data, &Progress::default()).unwrap();
    assert!((bpm - 105.).abs() < 0.1, "{bpm}");
}

#[test]
#[ignore = "Requires installed 4stems weights and BTRACK_TEST_WAV"]
fn local_model_to_card() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let (mut song, source) = media::import(
        root,
        &PathBuf::from(std::env::var_os("BTRACK_TEST_WAV").unwrap()),
        1,
        &Progress::default(),
    )?;
    println!("{} frames at {} BPM", song.frames, song.mix.bpm);
    let job = Job::default();
    let start = Instant::now();
    let audio = media::separate(root, &song, &source, &job)?;
    println!("Separation with ONNX and WAV save: {:.2?}", start.elapsed());
    assert_eq!(job.percent.load(Ordering::Relaxed), 100);
    assert_eq!(audio.stems.len(), song.frames);
    if let Some(path) = std::env::var_os("BTRACK_REFERENCE") {
        let mut reference = hound::WavReader::open(path)?;
        assert_eq!(reference.spec(), media::spec(8));
        assert_eq!(reference.duration() as usize, song.frames);
        let mut samples = reference.samples::<i16>();
        let mut peaks = [0i32; 8];
        let mut changed = [0usize; 8];
        for frame in &audio.stems {
            for c in 0..8 {
                let expected = samples.next().unwrap()? as i32;
                let delta = (expected - (frame[c] * btrack_stems::PCM_SCALE) as i32).abs();
                peaks[c] = peaks[c].max(delta);
                changed[c] += usize::from(delta > 0);
            }
        }
        println!("Max absolute PCM16 differences {peaks:?}, changed {changed:?}");
        assert!(peaks.iter().all(|d| *d <= 2));
    }
    song.stems = true;
    song.mix.channels[CLICK].muted = false;
    let mut lib = Library {
        songs: vec![song],
        ..Default::default()
    };
    lib.add_to_set(0, 0)?;
    export::card(root, root, &lib, true, &Progress::default())?;
    let dir = root.join("BTRACK/library/0001");
    assert_eq!(
        hound::WavReader::open(dir.join("audio.wav"))?.spec(),
        media::spec(9)
    );
    let json: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("track.json"))?)?;
    assert_eq!(
        json["routes"],
        serde_json::json!([64, 128, 65, 130, 68, 136, 80, 160, 192])
    );
    if let Some(program) = std::env::var_os("BTRACK_CHECK") {
        assert!(
            std::process::Command::new(program)
                .arg(root)
                .status()?
                .success()
        );
    }
    Ok(())
}

#[test]
fn cancelled_separation_preserves_previous_stems() -> Result<()> {
    let (temp, song, a) = source();
    let path = song.path(temp.path()).join("stems.wav");
    fs::write(&path, b"previous")?;
    let job = Job::default();
    job.cancel.store(true, Ordering::Relaxed);
    assert!(media::separate(temp.path(), &song, &a, &job).is_err());
    assert_eq!(fs::read(path)?, b"previous");
    Ok(())
}

#[test]
fn muted_drums_overload_does_not_block_card() -> Result<()> {
    let (temp, mut song, _) = source();
    song.stems = true;
    song.mix.channels[1].muted = true;
    let mut wav =
        hound::WavWriter::create(song.path(temp.path()).join("stems.wav"), media::spec(8))?;
    for n in 0..song.frames {
        for c in 0..8 {
            wav.write_sample(if n == 1 && c == 2 { 20000i16 } else { 0 })?;
        }
    }
    wav.finalize()?;
    let lib = Library {
        songs: vec![song],
        ..Default::default()
    };
    let result = export::card(temp.path(), temp.path(), &lib, false, &Progress::default())?;
    assert!(result.warnings.is_empty());
    let dir = temp.path().join("BTRACK/library/0001");
    let json: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("track.json"))?)?;
    assert_eq!(
        (json["routes"][2].as_u64(), json["routes"][3].as_u64()),
        (Some(0), Some(0))
    );
    Ok(())
}

#[test]
fn overload_warns_and_preserves_balance() -> Result<()> {
    let (temp, mut song, _) = source();
    song.stems = true;
    let mut wav =
        hound::WavWriter::create(song.path(temp.path()).join("stems.wav"), media::spec(8))?;
    for _ in 0..song.frames {
        for x in [0i16, 0, 24576, 0, 0, 12288, 0, 0] {
            wav.write_sample(x)?;
        }
    }
    wav.finalize()?;
    let root = temp.path();
    let a = Audio::load(root, &song)?;
    let progress = Progress::default();
    let stereo = root.join("mix.wav");
    let result = export::stereo(&stereo, &song, &a, &progress)?;
    assert_eq!(result.warnings.len(), 1);
    let lib = Library {
        songs: vec![song],
        ..Default::default()
    };
    let report = export::card(root, root, &lib, false, &progress)?;
    assert_eq!(report.warnings.len(), 1);
    assert!(report.warnings[0].contains("Ударные"));
    for (file, left, right) in [
        (stereo, 0, 1),
        (root.join("BTRACK/library/0001/audio.wav"), 2, 5),
    ] {
        let mut r = hound::WavReader::open(file)?;
        let samples = r.samples::<i16>().take(8).collect::<Result<Vec<_>, _>>()?;
        assert!((32000..32767).contains(&samples[left]));
        assert!((samples[left] as i32 - 2 * samples[right] as i32).abs() <= 1);
    }
    Ok(())
}

#[test]
#[ignore = "Reads a local library specified by BTRACK_BENCH_LIBRARY"]
fn time_library_load() -> Result<()> {
    let root = PathBuf::from(std::env::var_os("BTRACK_BENCH_LIBRARY").unwrap());
    for song in Library::open(&root)?.songs {
        let start = Instant::now();
        let audio = Audio::load(&root, &song)?;
        eprintln!(
            "{}s, stems={}, loaded in {:?}",
            song.seconds(),
            song.stems,
            start.elapsed()
        );
        assert_eq!(audio.original.len(), song.frames);
        if song.stems {
            assert_eq!(audio.stems.len(), song.frames);
        }
    }
    Ok(())
}

fn test_library() -> Library {
    Library {
        songs: (1..=3)
            .map(|id| Song {
                id,
                title: format!("Трек {id}"),
                frames: 1024,
                stems: false,
                mix: Mix::default(),
            })
            .collect(),
        selected: 2,
        playlists: vec![Playlist {
            title: "Основной сет".into(),
            order: vec![0, 1, 2, 1, 2, 0],
            auto: true,
        }],
        active: 0,
    }
}

#[test]
fn deletion_preserves_playing_occurrence_and_valid_selection() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut lib = test_library();
    let pos = lib.edit(dir.path(), |lib| Ok(lib.remove(1, Some(4))))?;
    assert_eq!(pos, Some(2));
    assert_eq!(lib.selected, 1);
    assert_eq!(lib.order(), [0, 1, 1, 0]);
    assert_eq!(lib.songs[lib.selected].id, 3);
    assert_eq!(lib.remove(1, pos), None);
    assert_eq!(lib.selected, 0);
    assert_eq!(lib.order(), [0, 0]);
    lib.edit(dir.path(), |lib| Ok(lib.remove(0, None)))?;
    let lib = Library::open(dir.path())?;
    assert!(lib.songs.is_empty() && lib.order().is_empty());
    assert_eq!(lib.selected, 0);
    Ok(())
}

#[test]
fn failed_library_changes_preserve_tracks_and_files() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut lib = test_library();
    let dir = lib.songs[0].path(temp.path());
    fs::create_dir(&dir)?;
    fs::write(dir.join("notes.txt"), "keep")?;
    assert!(media::discard_copy(&dir).is_err());
    assert!(dir.join("notes.txt").exists());
    let result = lib.edit(&temp.path().join("missing"), |lib| Ok(lib.remove(0, None)));
    assert!(result.is_err());
    assert_eq!(lib.songs.len(), 3);
    assert_eq!(lib.order(), test_library().order());
    lib.playlists[0].order = vec![0; 128];
    assert!(lib.add_to_set(1, 0).is_err());
    assert_eq!(lib.order().len(), 128);
    Ok(())
}

#[test]
fn safe_renamed_titles() {
    assert_eq!(project::checked_title("  Песня №1  ").unwrap(), "Песня №1");
    for title in ["   ", "a/b", "a\\b", "a\0b", &"я".repeat(41)] {
        assert!(project::checked_title(title).is_err());
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn library_context_menu(cx: &mut gpui::TestAppContext) {
    use gpui::{MouseButton, VisualTestContext};
    let (temp, first, _) = source();
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut s = Studio::new(temp.path().to_owned(), mpsc::channel().1, window, cx);
        s.lib = test_library();
        s.lib.songs[0] = first;
        s.set_pos = Some(4);
        s.audio = Some(Arc::new(Audio::new(vec![[0.; 2]; 1024], vec![])));
        s.frame = 555;
        s
    });
    let click = |cx: &mut VisualTestContext, selector| {
        let pos = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_click(pos, Default::default());
    };
    let menu = |cx: &mut VisualTestContext| {
        let pos = cx.debug_bounds("library-1").unwrap().center();
        cx.simulate_mouse_down(pos, MouseButton::Right, Default::default());
        cx.simulate_mouse_up(pos, MouseButton::Right, Default::default());
        view.read_with(cx, |s, _| {
            assert!(matches!(s.dialog, Some(Dialog::SongMenu(1, _))))
        });
    };
    menu(cx);
    cx.simulate_click(gpui::point(px(10.), px(10.)), Default::default());
    view.read_with(cx, |s, _| assert!(s.dialog.is_none()));
    menu(cx);
    click(cx, "Добавить в плейлист…");
    click(cx, "target-0");
    view.read_with(cx, |s, _| {
        assert_eq!(s.lib.order().last(), Some(&1));
        assert_eq!((s.lib.selected, s.set_pos, s.frame), (2, Some(4), 555));
    });
    menu(cx);
    click(cx, "Переименовать…");
    cx.simulate_keystrokes("backspace enter");
    view.read_with(cx, |s, _| {
        assert!(matches!(s.dialog, Some(Dialog::EditTitle(..))))
    });
    cx.simulate_keystrokes("n e w left backspace enter");
    let lib = Library::open(temp.path()).unwrap();
    assert_eq!(lib.songs[1].title, "nw");
    menu(cx);
    click(cx, "Удалить из библиотеки…");
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |s, _| assert_eq!(s.lib.songs.len(), 3));
    menu(cx);
    click(cx, "Удалить из библиотеки…");
    click(cx, "confirm-delete");
    view.read_with(cx, |s, _| {
        assert_eq!((s.lib.selected, s.set_pos, s.frame), (1, Some(2), 555));
        assert_eq!(s.lib.order(), [0, 1, 1, 0]);
    });
    menu(cx);
    click(cx, "Удалить из библиотеки…");
    click(cx, "confirm-delete");
    cx.run_until_parked();
    view.read_with(cx, |s, _| {
        assert_eq!((s.lib.selected, s.set_pos, s.frame), (0, None, 0));
        assert_eq!(s.lib.order(), [0, 0]);
        assert_eq!(s.audio.as_ref().unwrap().original.len(), 2048);
    });
}

#[test]
fn old_library_migrates_once_and_preserves_playlists() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let fixture = test_library();
    let old = serde_json::to_vec(&serde_json::json!({
        "songs": fixture.songs, "selected": fixture.selected,
        "order": fixture.order(), "auto": true,
    }))?;
    fs::write(root.join("library-v1.json"), &old)?;
    let mut lib = Library::open(root)?;
    assert_eq!(lib.selected, 2);
    assert_eq!(lib.order(), fixture.order());
    assert!(lib.playlist().unwrap().auto);
    assert_eq!(lib.playlist().unwrap().title, "Основной сет");
    assert!(lib.create_playlist(" основной СЕТ ", None).is_err());
    assert!(lib.create_playlist("  ", None).is_err());
    lib.create_playlist(" Репетиция ", None)?;
    assert_eq!(lib.active, 1);
    lib.add_to_set(1, 1)?;
    lib.add_to_set(2, 1)?;
    lib.add_to_set(1, 1)?;
    lib.create_playlist("Концерт", Some(0))?;
    assert_eq!(lib.active, 1);
    assert_eq!(lib.remove(1, Some(1)), Some(0));
    lib.save(root)?;
    assert_eq!(fs::read(root.join("library-v1.json"))?, old);
    let mut lib = Library::open(root)?;
    assert_eq!(lib.playlists[0].order, [0, 1, 1, 0]);
    assert_eq!(lib.playlists[2].order, [0]);
    assert_eq!(lib.order(), [1]);
    assert!(!lib.playlist().unwrap().auto);
    lib.delete_playlist(0);
    assert_eq!(lib.active, 0);
    assert_eq!(lib.playlist().unwrap().title, "Репетиция");
    lib.delete_playlist(0);
    lib.delete_playlist(0);
    lib.save(root)?;
    let mut lib = Library::open(root)?;
    assert!(lib.playlist().is_none());
    assert!(lib.order().is_empty());
    assert_eq!(lib.songs.len(), 2);
    lib.create_playlist("Первый", Some(1))?;
    assert_eq!(lib.order(), [1]);
    Ok(())
}

#[cfg(debug_assertions)]
#[gpui::test]
fn manage_playlists_from_sidebar_and_picker(cx: &mut gpui::TestAppContext) {
    use gpui::{MouseButton, VisualTestContext};
    let temp = tempfile::tempdir().unwrap();
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut s = Studio::new(temp.path().to_owned(), mpsc::channel().1, window, cx);
        s.lib = test_library();
        s.audio = Some(Arc::new(Audio::new(vec![[0.; 2]; 1024], vec![])));
        s.frame = 555;
        s
    });
    let click = |cx: &mut VisualTestContext, selector| {
        let pos = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_click(pos, Default::default());
    };
    let right = |cx: &mut VisualTestContext, selector| {
        let pos = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_mouse_down(pos, MouseButton::Right, Default::default());
        cx.simulate_mouse_up(pos, MouseButton::Right, Default::default());
    };
    click(cx, "new-playlist");
    cx.simulate_keystrokes("g i g enter");
    view.read_with(cx, |s, _| {
        assert_eq!(s.lib.active, 1);
        assert!(s.lib.order().is_empty());
    });
    click(cx, "options-1");
    click(cx, "Переименовать…");
    cx.simulate_keystrokes("l i v e enter");
    click(cx, "playlist-0");
    right(cx, "library-1");
    click(cx, "Добавить в плейлист…");
    assert!(cx.debug_bounds("target-0").is_some());
    click(cx, "target-1");
    right(cx, "library-0");
    click(cx, "Добавить в плейлист…");
    click(cx, "create-and-add");
    cx.simulate_keystrokes("l i v e enter");
    view.read_with(cx, |s, _| {
        assert!(matches!(s.dialog, Some(Dialog::EditTitle(..))))
    });
    cx.simulate_keystrokes("2 enter");
    view.read_with(cx, |s, _| {
        assert_eq!((s.lib.active, s.lib.selected, s.frame), (0, 2, 555));
        assert_eq!(s.lib.order(), test_library().order());
        assert_eq!(s.lib.playlists[1].title, "live");
        assert_eq!(s.lib.playlists[1].order, [1]);
        assert_eq!(s.lib.playlists[2].title, "live2");
        assert_eq!(s.lib.playlists[2].order, [0]);
    });
    right(cx, "playlist-1");
    click(cx, "Удалить плейлист…");
    cx.simulate_keystrokes("escape");
    assert_eq!(Library::open(temp.path()).unwrap().playlists.len(), 3);
    right(cx, "playlist-1");
    click(cx, "Удалить плейлист…");
    click(cx, "confirm-delete-playlist");
    let lib = Library::open(temp.path()).unwrap();
    assert_eq!(lib.playlists.len(), 2);
    assert_eq!(lib.playlists[1].title, "live2");
    assert_eq!(lib.songs.len(), 3);
}

#[test]
fn moving_an_entry_preserves_each_occurrence() -> Result<()> {
    for from in 0..6 {
        for gap in 0..=6 {
            for playing in 0..6 {
                let mut playlist = test_library().playlists.remove(0);
                let mut occurrences: Vec<_> = (0..6).collect();
                let mut dest = gap;
                if from < gap {
                    dest -= 1;
                }
                let item = occurrences.remove(from);
                occurrences.insert(dest, item);
                let original = playlist.order.clone();
                let pos = playlist.move_entry(from, gap, Some(playing))?.unwrap();
                assert_eq!(occurrences[pos], playing);
                assert_eq!(
                    playlist.order,
                    occurrences.iter().map(|&i| original[i]).collect::<Vec<_>>()
                );
            }
        }
    }
    let mut lib = test_library();
    lib.playlists[0].order = vec![0; 128];
    assert!(lib.insert_into_set(1, 0, Some(0)).is_err());
    assert_eq!(lib.playlists[0].move_entry(0, 128, Some(0))?, Some(127));
    assert_eq!(lib.order().len(), 128);
    Ok(())
}

#[cfg(debug_assertions)]
#[gpui::test]
fn drag_playlist_tracks(cx: &mut gpui::TestAppContext) {
    use gpui::{MouseButton::Left, VisualTestContext, point};
    let temp = tempfile::tempdir().unwrap();
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut s = Studio::new(temp.path().to_owned(), mpsc::channel().1, window, cx);
        s.lib = test_library();
        s.lib.playlists.push(Playlist {
            title: "Второй".into(),
            ..Default::default()
        });
        s.audio = Some(Arc::new(Audio::new(vec![[0.; 2]; 1024], vec![])));
        s.frame = 555;
        s.set_pos = Some(4);
        s
    });
    let drag = |cx: &mut VisualTestContext, source, target, dy, cancel| {
        let start = cx.debug_bounds(source).expect(source).center();
        let end = cx.debug_bounds(target).expect(target).center() + point(px(0.), px(dy));
        cx.simulate_mouse_down(start, Left, Default::default());
        cx.simulate_mouse_move(start + point(px(8.), px(1.)), Left, Default::default());
        cx.simulate_mouse_move(end, Left, Default::default());
        cx.update(|_, cx| assert!(cx.has_active_drag()));
        let preview = cx.debug_bounds("drag-preview").unwrap();
        assert!(
            preview.left() > end.x && preview.top() > end.y,
            "{preview:?} over {end:?}"
        );
        if cancel {
            cx.simulate_keystrokes("escape");
        }
        cx.simulate_mouse_up(end, Left, Default::default());
    };
    drag(cx, "library-1", "playlist-1", 0., false);
    view.read_with(cx, |s, _| {
        assert_eq!(s.lib.playlists[1].order, [1]);
        assert_eq!(
            (s.lib.active, s.lib.selected, s.frame, s.set_pos),
            (0, 2, 555, Some(4))
        );
    });
    cx.simulate_keystrokes("3");
    drag(cx, "library-1", "entry-0", -12., true);
    view.read_with(cx, |s, _| assert_eq!(s.lib.order(), test_library().order()));
    drag(cx, "library-1", "entry-0", -12., false);
    view.read_with(cx, |s, _| {
        assert_eq!(s.lib.order(), [1, 0, 1, 2, 1, 2, 0]);
        assert_eq!(s.set_pos, Some(5));
    });
    drag(cx, "entry-0", "entry-2", 12., false);
    view.read_with(cx, |s, _| assert_eq!(s.lib.order(), [0, 1, 1, 2, 1, 2, 0]));
    drag(cx, "entry-5", "entry-1", -12., false);
    view.read_with(cx, |s, _| {
        assert_eq!(s.lib.order(), [0, 2, 1, 1, 2, 1, 0]);
        assert_eq!((s.lib.selected, s.frame, s.set_pos), (2, 555, Some(1)));
    });
    let lib = Library::open(temp.path()).unwrap();
    assert_eq!(lib.order(), [0, 2, 1, 1, 2, 1, 0]);
    assert_eq!(lib.playlists[1].order, [1]);
    let pos = cx.debug_bounds("playlist-1").unwrap().center();
    cx.simulate_click(pos, Default::default());
    drag(cx, "library-2", "queue", 0., false);
    view.read_with(cx, |s, _| assert_eq!(s.lib.order(), [1, 2]));
    view.update(cx, |s, cx| {
        s.lib.playlists[1].order.clear();
        cx.notify();
    });
    cx.run_until_parked();
    drag(cx, "library-0", "queue", 0., false);
    view.read_with(cx, |s, _| assert_eq!(s.lib.order(), [0]));
    view.update(cx, |s, cx| {
        s.lib.playlists[1].order = vec![0; 90];
        cx.notify();
    });
    cx.run_until_parked();
    let start = cx.debug_bounds("library-1").unwrap().center();
    let queue = cx.debug_bounds("queue").unwrap();
    let edge = point(queue.center().x, queue.bottom() - px(3.));
    cx.simulate_mouse_down(start, Left, Default::default());
    cx.simulate_mouse_move(start + point(px(9.), px(0.)), Left, Default::default());
    cx.simulate_mouse_move(edge, Left, Default::default());
    for _ in 0..5 {
        cx.executor().advance_clock(Duration::from_millis(45));
        cx.run_until_parked();
    }
    view.read_with(cx, |s, _| assert!(s.queue_scroll.offset().y < -px(51.)));
    let dest = cx.debug_bounds("entry-4").unwrap().center() - point(px(0.), px(10.));
    cx.simulate_mouse_move(dest, Left, Default::default());
    cx.simulate_mouse_up(dest, Left, Default::default());
    view.read_with(cx, |s, _| {
        assert_eq!(s.lib.order().iter().position(|&i| i == 1), Some(4))
    });
}

#[test]
fn streamed_card_matches_mixer_for_every_frame() -> Result<()> {
    for stems in [false, true] {
        let (temp, mut song, _) = source();
        song.frames = 44111;
        song.stems = stems;
        song.mix.channels[CLICK].muted = false;
        song.mix.first = 8190;
        song.mix.channels[0].db = -5;
        song.mix.channels[SOURCE].db = -3;
        let root = temp.path();
        for (file, channels) in [("mix.wav", 2), ("stems.wav", 8)] {
            let mut writer =
                hound::WavWriter::create(song.path(root).join(file), media::spec(channels))?;
            for i in 0..song.frames * channels as usize {
                writer.write_sample((i % 1024) as i16 - 512)?;
            }
            writer.finalize()?;
        }
        let audio = Audio::load(root, &song)?;
        let mix = RenderMix::new(song.mix, Monitor::default());
        let lib = Library {
            songs: vec![song.clone()],
            ..Default::default()
        };
        export::card(root, root, &lib, false, &Progress::default())?;
        let mut reader = hound::WavReader::open(root.join("BTRACK/library/0001/audio.wav"))?;
        let mut samples = reader.samples::<i16>();
        for n in 0..song.frames {
            for &i in song.parts() {
                for x in mix.part(&audio, i, n) {
                    assert_eq!(samples.next().unwrap()?, media::pcm(x));
                }
            }
            assert_eq!(samples.next().unwrap()?, media::pcm(mix.tick(n)));
        }
        assert!(samples.next().is_none());
    }
    Ok(())
}

#[cfg(debug_assertions)]
#[gpui::test]
fn upload_dialog_uses_song_or_active_set(cx: &mut gpui::TestAppContext) {
    for mode in [Mode::Tracks, Mode::Mixer, Mode::Set] {
        let (dir, first, audio) = source();
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut s = Studio::new(dir.path().into(), mpsc::channel().1, window, cx);
            s.lib.songs.push(first);
            s.lib.playlists[0].order = vec![0, 0];
            s.mode = mode;
            s.audio = Some(Arc::new(audio));
            s
        });
        let pos = cx.debug_bounds("upload").unwrap().center();
        cx.simulate_click(pos, Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("close-upload").is_some());
        assert!(cx.debug_bounds("confirm-upload").is_none());
        view.read_with(cx, |s, _| {
            let Some(Dialog::Upload(u)) = &s.dialog else {
                panic!()
            };
            assert_eq!(u.set, mode == Mode::Set);
            assert_eq!(u.positions, if u.set { 2 } else { 1 });
            assert_eq!(
                u.title,
                if u.set {
                    "Основной сет"
                } else {
                    "Песня"
                }
            );
        });
        cx.simulate_keystrokes("escape");
        view.read_with(cx, |s, _| {
            assert!(matches!(&s.dialog,Some(Dialog::Upload(u)) if u.closing))
        });
    }
}

#[gpui::test]
fn about_shows_package_version_above_current_dialog(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut s = Studio::new(dir.path().into(), mpsc::channel().1, window, cx);
        s.dialog = Some(Dialog::Device);
        s
    });
    cx.dispatch_action(AboutStudio);
    cx.run_until_parked();
    let (title, details) = cx.pending_prompt().unwrap();
    assert_eq!(title, "BTrack Studio");
    assert_eq!(
        details.lines().next(),
        Some(concat!("Версия ", env!("CARGO_PKG_VERSION")))
    );
    cx.simulate_prompt_answer("Готово");
    view.read_with(cx, |s, _| assert!(matches!(s.dialog, Some(Dialog::Device))));
}
