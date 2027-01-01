use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const RATE: usize = 44100;
pub const TITLE_BYTES: usize = 80;
pub const CLICK: usize = 4;
pub const SOURCE: usize = 5;
pub const NAMES: [&str; 6] = ["Вокал", "Ударные", "Бас", "Прочее", "Клик", "Оригинал"];
pub const OUTPUTS: [&str; 4] = ["Без LINE", "OUT 1/2", "OUT 3/4", "OUT 5/6"];
pub const MONITORS: [&str; 5] = ["Общий микс", "OUT 1/2", "OUT 3/4", "OUT 5/6", "Наушники PH"];

#[derive(Clone, Copy, Serialize, Deserialize, Debug)]
pub struct Channel {
    pub db: i8,
    pub muted: bool,
    pub line: u8,
    pub phones: bool,
}
impl Channel {
    pub fn routes(&self) -> [u8; 2] {
        if self.muted {
            return [0, 0];
        }
        let l = if self.line == 0 {
            0
        } else {
            1 << (2 * (self.line - 1))
        };
        [
            l | if self.phones { 64 } else { 0 },
            (l << 1) | if self.phones { 128 } else { 0 },
        ]
    }
}
#[derive(Clone, Copy, Serialize, Deserialize, Debug)]
pub struct Mix {
    pub channels: [Channel; 6],
    pub bpm: f64,
    pub meter: u8,
    pub first: usize,
}
impl Default for Mix {
    fn default() -> Self {
        let mut channels = [0, 1, 2, 3, 0, 1].map(|line| Channel {
            db: 0,
            muted: false,
            line,
            phones: true,
        });
        channels[CLICK].muted = true;
        channels[CLICK].db = -9;
        Self {
            channels,
            bpm: 120.,
            meter: 4,
            first: 0,
        }
    }
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Song {
    pub id: usize,
    pub title: String,
    pub frames: usize,
    pub stems: bool,
    pub mix: Mix,
}
impl Song {
    pub fn path(&self, root: &Path) -> PathBuf {
        root.join(format!("song-{}", self.id))
    }
    pub fn parts(&self) -> &'static [usize] {
        if self.stems { &[0, 1, 2, 3] } else { &[SOURCE] }
    }
    pub fn lanes(&self) -> &'static [usize] {
        if self.stems {
            &[0, 1, 2, 3, CLICK]
        } else {
            &[SOURCE, CLICK]
        }
    }
    pub fn seconds(&self) -> usize {
        self.frames / RATE
    }
}
#[derive(Clone, Serialize, Deserialize, Debug, Default)]
pub struct Playlist {
    pub title: String,
    pub order: Vec<usize>,
    pub auto: bool,
}

impl Playlist {
    /// The gap is measured before removing the source. Remap the playing
    /// occurrence by position because a song may occur more than once.
    pub fn move_entry(
        &mut self,
        from: usize,
        gap: usize,
        playing: Option<usize>,
    ) -> Result<Option<usize>> {
        ensure!(
            from < self.order.len() && gap <= self.order.len(),
            "Позиция вне плейлиста"
        );
        let to = if gap > from { gap - 1 } else { gap };
        let song = self.order.remove(from);
        self.order.insert(to, song);
        Ok(playing.map(|pos| {
            if pos == from {
                to
            } else if (to..from).contains(&pos) {
                pos + 1
            } else if from < pos && pos <= to {
                pos - 1
            } else {
                pos
            }
        }))
    }
}

#[derive(Deserialize)]
struct LibraryV1 {
    songs: Vec<Song>,
    selected: usize,
    order: Vec<usize>,
    auto: bool,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Library {
    pub songs: Vec<Song>,
    pub selected: usize,
    pub playlists: Vec<Playlist>,
    pub active: usize,
}
impl Default for Library {
    fn default() -> Self {
        Self {
            songs: vec![],
            selected: 0,
            active: 0,
            playlists: vec![Playlist {
                title: "Основной сет".into(),
                ..Default::default()
            }],
        }
    }
}
impl Library {
    pub fn playlist(&self) -> Option<&Playlist> {
        self.playlists.get(self.active)
    }

    pub fn order(&self) -> &[usize] {
        self.playlist().map_or(&[], |p| &p.order)
    }

    pub fn playlist_title(&self, name: &str, except: Option<usize>) -> Result<String> {
        let name = name.trim();
        ensure!(!name.is_empty(), "Введите название плейлиста");
        ensure!(
            !name.chars().any(char::is_control) && name.len() <= TITLE_BYTES,
            "Укажите название без управляющих символов, до {TITLE_BYTES} байт в UTF-8"
        );
        let key = name.to_lowercase();
        ensure!(
            !self
                .playlists
                .iter()
                .enumerate()
                .any(|(i, p)| Some(i) != except && p.title.to_lowercase() == key),
            "Плейлист с таким названием уже есть"
        );
        Ok(name.to_owned())
    }

    pub fn create_playlist(&mut self, name: &str, song: Option<usize>) -> Result<()> {
        let title = self.playlist_title(name, None)?;
        if let Some(i) = song {
            ensure!(i < self.songs.len(), "Песня не найдена");
        }
        if song.is_none() || self.playlists.is_empty() {
            self.active = self.playlists.len();
        }
        self.playlists.push(Playlist {
            title,
            order: song.into_iter().collect(),
            auto: false,
        });
        Ok(())
    }

    pub fn delete_playlist(&mut self, index: usize) {
        self.playlists.remove(index);
        if self.active > index {
            self.active -= 1;
        } else if self.active == index {
            self.active = index.min(self.playlists.len().saturating_sub(1));
        }
    }

    pub fn add_to_set(&mut self, index: usize, target: usize) -> Result<()> {
        self.insert_into_set(index, target, None)
    }

    pub fn insert_into_set(
        &mut self,
        index: usize,
        target: usize,
        gap: Option<usize>,
    ) -> Result<()> {
        ensure!(index < self.songs.len(), "Песня не найдена");
        let playlist = self
            .playlists
            .get_mut(target)
            .context("Плейлист не найден")?;
        ensure!(playlist.order.len() < 128, "В плейлисте уже 128 позиций");
        let gap = gap.unwrap_or(playlist.order.len());
        ensure!(gap <= playlist.order.len(), "Позиция вне плейлиста");
        playlist.order.insert(gap, index);
        Ok(())
    }

    // Both the library selection and the set use indices, not song IDs.
    // Preserve the exact playing occurrence even if the set has repeats.
    pub fn remove(&mut self, index: usize, position: Option<usize>) -> Option<usize> {
        let next_position = position
            .filter(|&p| self.order().get(p).is_some_and(|&i| i != index))
            .map(|p| self.order()[..p].iter().filter(|&&i| i != index).count());
        self.songs.remove(index);
        for list in &mut self.playlists {
            list.order.retain_mut(|i| {
                if *i == index {
                    return false;
                }
                if *i > index {
                    *i -= 1;
                }
                true
            });
        }
        if self.selected > index {
            self.selected -= 1;
        } else if self.selected == index {
            self.selected = index.min(self.songs.len().saturating_sub(1));
            return None;
        }
        next_position
    }

    // Publish the edited state only once the atomic library write succeeds.
    pub fn edit<T>(
        &mut self,
        root: &Path,
        change: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let mut next = self.clone();
        let result = change(&mut next)?;
        next.save(root)?;
        *self = next;
        Ok(result)
    }

    pub fn open(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;
        let path = root.join("library-v2.json");
        let lib: Self = if path.try_exists()? {
            serde_json::from_slice(&fs::read(path)?)?
        } else {
            let old = root.join("library-v1.json");
            if !old.try_exists()? {
                return Ok(Self::default());
            }
            let old: LibraryV1 = serde_json::from_slice(&fs::read(old)?)?;
            Self {
                songs: old.songs,
                selected: old.selected,
                active: 0,
                playlists: vec![Playlist {
                    title: "Основной сет".into(),
                    order: old.order,
                    auto: old.auto,
                }],
            }
        };
        ensure!(
            (lib.selected < lib.songs.len() || (lib.selected == 0 && lib.songs.is_empty()))
                && lib.active < lib.playlists.len().max(1)
                && lib.playlists.iter().all(|p| !p.title.trim().is_empty()
                    && p.title.len() <= TITLE_BYTES
                    && p.order.len() <= 128
                    && p.order.iter().all(|i| *i < lib.songs.len())),
            "Неверные ссылки в библиотеке"
        );
        for song in &lib.songs {
            let m = song.mix;
            ensure!(
                (1..=RATE * 60 * 20).contains(&song.frames)
                    && !song.title.contains(['/', '\\'])
                    && m.channels[CLICK].line == 0
                    && m.channels[CLICK].phones
                    && m.channels
                        .iter()
                        .all(|c| c.line <= 3 && (-60..=6).contains(&c.db))
                    && (30.0..=300.).contains(&m.bpm)
                    && [3, 4].contains(&m.meter)
                    && m.first < song.frames,
                "Повреждены настройки песни"
            );
        }
        Ok(lib)
    }
    pub fn save(&self, root: &Path) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer_pretty(&mut tmp, self)?;
        tmp.as_file().sync_all()?;
        tmp.persist(root.join("library-v2.json"))
            .context("Сохранение библиотеки")?;
        Ok(())
    }
}

pub fn checked_title(text: &str) -> Result<&str> {
    let text = text.trim();
    ensure!(!text.is_empty(), "Введите название песни");
    ensure!(
        !text.contains(['/', '\\']) && !text.chars().any(char::is_control),
        "Уберите из названия слеши и управляющие символы"
    );
    ensure!(
        text.len() <= TITLE_BYTES,
        "Сократите название до {TITLE_BYTES} байт в UTF-8"
    );
    Ok(text)
}

pub fn title(path: &Path) -> String {
    let mut title = String::new();
    for c in path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .filter(|c| !c.is_control() && *c != '\\')
    {
        if title.len() + c.len_utf8() > TITLE_BYTES {
            break;
        }
        title.push(c);
    }
    if title.trim().is_empty() {
        "Без названия".into()
    } else {
        title
    }
}

pub fn clock(seconds: usize) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
