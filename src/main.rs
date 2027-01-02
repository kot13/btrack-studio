mod progress;
use progress::Progress;
mod audio;
mod export;
mod media;
mod project;
mod tempo;
#[cfg(test)]
mod tests;
#[cfg(all(target_os = "macos", not(test)))]
mod tray;
mod ui;
mod usb;

use anyhow::Result;
use audio::{Monitor, Player, RenderMix};
use gpui::{
    App, Bounds, Context, FocusHandle, PathPromptOptions, QuitMode, TitlebarOptions, Window,
    WindowBounds, WindowOptions, prelude::*, px, size,
};
use media::{Audio, Job};
use project::{Library, RATE, Song};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Tracks,
    Mixer,
    Set,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum FileAction {
    Load(usize),
    Import,
    Wav,
    Song,
    Set,
}
enum Finished {
    Import(Song, Audio),
    Loaded(usize, Option<usize>, Audio),
    Separated(Audio),
    Export(PathBuf, export::Report),
}

#[derive(Clone, Copy)]
enum TitleTarget {
    Song(usize),
    Playlist(usize),
    NewPlaylist(Option<usize>),
}

enum Dialog {
    Upload(Box<usb::upload::Upload>),
    Device,
    SongMenu(usize, gpui::Point<gpui::Pixels>),
    PlaylistMenu(usize, gpui::Point<gpui::Pixels>),
    PickPlaylist(usize),
    DeletePlaylist(usize),
    EditTitle(TitleTarget, ui::TitleInput),
    Delete(usize),
    CopyWarning(String),
    Settings,
    Busy(FileAction, Arc<Progress>, Instant),
    Done(PathBuf, export::Report),
    Failed(FileAction, String),
    Tempo(TempoInput),
}

struct TempoInput {
    text: String,
    selected: bool,
}

enum DragKind {
    Seek { resume: bool },
    Pan { origin: gpui::Pixels, moved: bool },
}

struct TimelineDrag {
    bounds: Bounds<gpui::Pixels>,
    start: usize,
    span: usize,
    kind: DragKind,
}

struct Studio {
    device: ui::DevicePanel,
    #[cfg(all(target_os = "macos", not(test)))]
    _tray: tray::Tray,
    timeline_drag: Option<TimelineDrag>,
    follow_position: bool,
    view_start: usize,
    dialog: Option<Dialog>,
    format: FileAction,

    focus: FocusHandle,
    mode: Mode,
    root: PathBuf,
    pending_files: mpsc::Receiver<PathBuf>,
    lib: Library,
    audio: Option<Arc<Audio>>,
    player: Option<Player>,
    monitor: Monitor,
    levels: [f32; 7],
    frame: usize,
    zoom: f32,
    set_pos: Option<usize>,
    playlist_scroll: gpui::ScrollHandle,
    queue_scroll: gpui::ScrollHandle,
    drag_pointer: Option<gpui::Point<gpui::Pixels>>,
    message: String,
    error: bool,
    working: bool,
    job: Option<Arc<Job>>,

    dirty: Option<Instant>,
    taps: Vec<Instant>,
    read_only: bool,
}
impl Studio {
    fn new(
        root: PathBuf,
        pending_files: mpsc::Receiver<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let load = Library::open(&root);
        let problem = load
            .as_ref()
            .err()
            .map(|e| format!("Библиотека недоступна: {e}"));
        let mut app = Self {
            device: ui::DevicePanel::default(),
            focus,
            mode: Mode::Tracks,
            root,
            pending_files,
            lib: load.unwrap_or_default(),
            audio: None,
            player: None,
            monitor: Monitor::default(),
            levels: [0.; 7],
            frame: 0,
            zoom: 1.,
            set_pos: None,
            playlist_scroll: gpui::ScrollHandle::new(),
            queue_scroll: gpui::ScrollHandle::new(),
            drag_pointer: None,
            error: problem.is_some(),
            read_only: problem.is_some(),
            message: problem.unwrap_or_default(),
            working: false,
            job: None,
            #[cfg(all(target_os = "macos", not(test)))]
            _tray: tray::Tray::new(),
            timeline_drag: None,
            follow_position: true,
            view_start: 0,
            dialog: None,
            format: FileAction::Song,
            dirty: None,
            taps: vec![],
        };
        #[cfg(not(test))]
        {
            let studio = cx.weak_entity();
            window.on_window_should_close(cx, move |_, cx| {
                studio.update(cx, |s, cx| s.can_quit(cx)).unwrap_or(true)
            });
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                #[cfg(all(target_os = "macos", not(test)))]
                let _ = cx.update(|cx| tray::dispatch(cx));
                if this.update(cx, |studio, cx| studio.tick(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        if let Ok(path) = app.pending_files.try_recv() {
            app.file(FileAction::Import, path, cx)
        } else if !app.lib.songs.is_empty() {
            app.load(app.lib.selected, None, cx)
        }
        app
    }
    fn song(&self) -> Option<&Song> {
        self.lib.songs.get(self.lib.selected)
    }
    fn save(&mut self) {
        self.dirty = None;
        if self.read_only {
            return;
        }
        if let Err(e) = self.lib.save(&self.root) {
            self.fail(format!("Не удалось сохранить: {e}"))
        }
    }
    fn changed(&mut self) {
        self.dirty = Some(Instant::now());
        if let (Some(p), Some(song)) = (&self.player, self.song()) {
            p.mix(RenderMix::new(song.mix, self.monitor))
        }
    }
    fn fail(&mut self, msg: String) {
        self.message = msg;
        self.error = true
    }
    fn tick(&mut self, cx: &mut Context<Self>) {
        if let Some(Dialog::Upload(upload)) = &self.dialog {
            if upload.closing && upload.finished() {
                self.dialog = None;
            }
            cx.notify();
        }
        if self.device.poll() {
            cx.notify();
        }
        self.scroll_during_drag(cx);
        if !self.working
            && !cx.has_active_drag()
            && self.dialog.is_none()
            && self.timeline_drag.is_none()
            && let Ok(path) = self.pending_files.try_recv()
        {
            self.file(FileAction::Import, path, cx);
            cx.notify();
        }
        if self
            .dirty
            .is_some_and(|t| t.elapsed() > Duration::from_millis(350))
        {
            self.save();
            cx.notify()
        }
        if self.job.is_some() || matches!(self.dialog, Some(Dialog::Busy(..))) {
            cx.notify()
        }
        if let Some(p) = &self.player {
            self.frame = p.position();
            self.levels = p.peaks();
            if p.failed() {
                self.pause();
                self.fail("Ошибка аудиовыхода. Проверьте устройство.".into())
            } else if self.song().is_some_and(|s| self.frame >= s.frames)
                && self.dialog.is_none()
                && !cx.has_active_drag()
            {
                self.pause();
                if let Some(i) = self.set_pos.filter(|i| {
                    !self.working
                        && self
                            .lib
                            .playlist()
                            .is_some_and(|p| p.auto && i + 1 < p.order.len())
                }) {
                    self.load_next(i + 1, cx);
                }
            }
            cx.notify();
        }
    }
    fn pause(&mut self) {
        if let Some(p) = self.player.take() {
            self.frame = p.position()
        }
        self.levels = [0.; 7];
    }
    fn seek(&mut self, n: usize) {
        self.follow_position = true;
        if let Some(s) = self.song() {
            self.frame = n.min(s.frames - 1)
        }
        if let Some(p) = &self.player {
            p.seek(self.frame)
        }
    }
    fn play(&mut self) {
        if self.player.is_some() {
            self.pause();
            return;
        }
        let Some(a) = self.audio.clone() else { return };
        if self.frame >= a.original.len() {
            self.frame = 0
        }
        let mix = RenderMix::new(self.song().unwrap().mix, self.monitor);
        match Player::start(a, mix, self.frame) {
            Ok(p) => {
                self.player = Some(p);
                self.error = false;
                self.message.clear()
            }
            Err(e) => self.fail(format!("Аудиовыход: {e}")),
        }
    }
    fn run(
        &mut self,
        label: &str,
        work: impl FnOnce() -> Result<Finished> + Send + 'static,
        autoplay: bool,
        cx: &mut Context<Self>,
    ) {
        self.working = true;
        self.error = false;
        self.message = label.into();
        let task = cx.background_spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                s.working = false;
                s.job = None;
                s.message.clear();
                match result {
                    Err(e) => {
                        if let Some(Dialog::Busy(action, ..)) = s.dialog {
                            s.dialog = Some(Dialog::Failed(action, format!("{e:#}")));
                        } else {
                            s.fail(format!("{e:#}"));
                        }
                    }
                    Ok(Finished::Export(path, report)) => {
                        s.message = format!("Экспортировано · {}", path.display());
                        s.dialog = Some(Dialog::Done(path, report))
                    }
                    Ok(finished) => {
                        s.pause();
                        let (i, a) = match finished {
                            Finished::Import(song, a) => {
                                let i = s.lib.songs.len();
                                s.lib.songs.push(song);
                                s.set_pos = None;
                                s.mode = Mode::Tracks;
                                (i, a)
                            }
                            Finished::Loaded(i, pos, a) => {
                                // The queue may have changed while the WAV was loading.
                                s.set_pos = pos.filter(|&k| s.lib.order().get(k) == Some(&i));
                                (i, a)
                            }
                            Finished::Separated(a) => {
                                let i = s.lib.selected;
                                s.lib.songs[i].stems = true;
                                s.message = "Готово · вокал направлен только в PH".into();
                                (i, a)
                            }
                            _ => unreachable!(),
                        };
                        s.lib.selected = i;
                        s.audio = Some(Arc::new(a));
                        s.frame = 0;
                        s.zoom = 1.;
                        s.timeline_drag = None;
                        s.follow_position = true;
                        s.view_start = 0;
                        s.dialog = None;
                        s.monitor = Monitor::default();
                        s.taps.clear();
                        s.save();
                        if autoplay {
                            s.play()
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach()
    }
    fn load(&mut self, i: usize, set_pos: Option<usize>, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        if i == self.lib.selected && self.audio.is_some() {
            self.set_pos = set_pos;
            return;
        }
        self.start_load(i, set_pos, false, cx)
    }
    fn load_next(&mut self, pos: usize, cx: &mut Context<Self>) {
        self.start_load(self.lib.order()[pos], Some(pos), true, cx)
    }
    fn start_load(&mut self, i: usize, pos: Option<usize>, autoplay: bool, cx: &mut Context<Self>) {
        self.pause();
        let song = self.lib.songs[i].clone();
        let root = self.root.clone();
        let progress = Arc::new(Progress::default());
        self.dialog = Some(Dialog::Busy(
            FileAction::Load(i),
            progress.clone(),
            Instant::now(),
        ));
        self.run(
            "Открываю песню…",
            move || {
                Ok(Finished::Loaded(
                    i,
                    pos,
                    Audio::load_with_progress(&root, &song, &progress)?,
                ))
            },
            autoplay,
            cx,
        )
    }
    fn jump_to_end(&mut self) {
        // Only a natural playback completion may advance the AUTO queue.
        self.pause();
        if let Some(song) = self.song() {
            self.frame = song.frames;
            self.follow_position = true;
        }
    }
    fn separate(&mut self, cx: &mut Context<Self>) {
        if self.working || self.audio.is_none() {
            return;
        }
        self.pause();
        let root = self.root.clone();
        let song = self.song().unwrap().clone();
        let source = self.audio.as_ref().unwrap().clone();
        let job = Arc::new(Job::default());
        self.job = Some(job.clone());
        self.run(
            "Разделение",
            move || {
                Ok(Finished::Separated(media::separate(
                    &root, &song, &source, &job,
                )?))
            },
            false,
            cx,
        )
    }
    fn prompt(&mut self, action: FileAction, cx: &mut Context<Self>) {
        if self.working || self.read_only {
            return;
        }

        let import = action == FileAction::Import;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: import,
            directories: !import,
            multiple: false,
            prompt: Some(
                if import {
                    "Импортировать"
                } else {
                    "Выбрать папку"
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let result = rx.await;
            let _ = this.update(cx, |s, cx| {
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            s.file(action, path, cx)
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        s.dialog = Some(Dialog::Failed(
                            action,
                            "Не удалось открыть окно выбора файлов".into(),
                        ))
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn file(&mut self, action: FileAction, path: PathBuf, cx: &mut Context<Self>) {
        if self.working || self.read_only {
            return;
        }
        let root = self.root.clone();
        let progress = Arc::new(Progress::default());
        self.dialog = Some(Dialog::Busy(action, progress.clone(), Instant::now()));
        self.pause();
        if action == FileAction::Import {
            let id = self.lib.songs.len() + 1;
            self.run(
                "Импорт и анализ темпа…",
                move || {
                    let (song, a) = media::import(&root, &path, id, &progress)?;
                    Ok(Finished::Import(song, a))
                },
                false,
                cx,
            )
        } else if let Some(a) = self.audio.clone() {
            let lib = self.lib.clone();
            self.run(
                "Экспорт и проверка…",
                move || {
                    if action == FileAction::Wav {
                        let song = &lib.songs[lib.selected];
                        let out = path.join(format!("{} - Mix.wav", song.title));
                        let report = export::stereo(&out, song, &a, &progress)?;
                        Ok(Finished::Export(out, report))
                    } else {
                        let report =
                            export::card(&path, &root, &lib, action == FileAction::Set, &progress)?;
                        Ok(Finished::Export(path.join("BTRACK"), report))
                    }
                },
                false,
                cx,
            )
        }
    }
}
impl Drop for Studio {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed)
        }
        if self.dirty.is_some() {
            self.save()
        }
    }
}
gpui::actions!(
    studio,
    [AboutStudio, QuitStudio, HideStudio, ToggleFullscreen]
);
fn local_file(value: &str) -> Option<PathBuf> {
    let url = url::Url::parse(value).ok()?;
    if url.scheme() != "file" {
        return None;
    }
    url.to_file_path().ok()
}

fn main() {
    let root = std::env::var_os("BTRACK_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::data_local_dir().unwrap().join("BTrack Studio"));
    let (send, pending_files) = mpsc::channel();
    for path in std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        let _ = send.send(path);
    }
    let app = gpui_platform::application().with_quit_mode(QuitMode::LastWindowClosed);
    // Finder can deliver URLs before the first window exists or during a job.
    app.on_open_urls(move |urls| {
        for path in urls.iter().filter_map(|s| local_file(s)) {
            let _ = send.send(path);
            #[cfg(all(target_os = "macos", not(test)))]
            tray::request_show();
        }
    });
    app.run(move |cx: &mut App| {
        use gpui::{KeyBinding, Menu, MenuItem};
        cx.bind_keys([
            KeyBinding::new("cmd-q", QuitStudio, None),
            KeyBinding::new("cmd-w", QuitStudio, None),
            KeyBinding::new("cmd-h", HideStudio, None),
            KeyBinding::new("ctrl-cmd-f", ToggleFullscreen, None),
        ]);
        cx.on_action(|_: &HideStudio, cx| cx.hide());
        cx.set_menus([Menu::new("BTrack Studio").items([
            MenuItem::action("О программе", AboutStudio),
            MenuItem::separator(),
            MenuItem::action("Скрыть BTrack Studio", HideStudio),
            MenuItem::action("Полноэкранный режим", ToggleFullscreen),
            MenuItem::separator(),
            MenuItem::action("Завершить BTrack Studio", QuitStudio),
        ])]);
        let bounds = Bounds::centered(None, size(px(1190.), px(720.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.), px(610.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("BTrack Studio".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                let studio = cx.new(|cx| Studio::new(root, pending_files, window, cx));
                let weak = studio.downgrade();
                cx.on_action(move |_: &QuitStudio, cx| {
                    if weak.update(cx, |s, cx| s.can_quit(cx)).unwrap_or(true) {
                        cx.quit();
                    }
                });
                studio
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true)
    });
}
