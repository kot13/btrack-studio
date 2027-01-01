use super::*;
use gpui::{ClipboardItem, HighlightStyle, StyledText, anchored};
use unicode_segmentation::UnicodeSegmentation;

const DANGER: u32 = 0xb44537;

impl Studio {
    pub(super) fn playlists_panel(&self, cx: &Context<Self>) -> Div {
        let mut lists = col()
            .id("playlists")
            .track_scroll(&self.playlist_scroll)
            .max_h(px(175.))
            .overflow_y_scroll()
            .gap_1();
        for (i, list) in self.lib.playlists.iter().enumerate() {
            let active = i == self.lib.active;
            let full = list.order.len() >= 128;
            let more = move |s: &mut Studio, point| {
                if !s.working && !s.read_only {
                    s.dialog = Some(Dialog::PlaylistMenu(i, point));
                }
            };
            lists = lists.child(
                row()
                    .gap_1()
                    .h(px(33.))
                    .flex_shrink_0()
                    .rounded_md()
                    .bg(rgb(if active { SOFT } else { WHITE }))
                    .drag_over::<drag::LibraryTrack>(move |style, _, _, _| {
                        if full {
                            style.bg(rgb(0xffeeea)).border_1().border_color(rgb(DANGER))
                        } else {
                            style.bg(rgb(0xb3dfd0)).border_1().border_color(rgb(HOT))
                        }
                    })
                    .on_drop(cx.listener(move |s, track: &drag::LibraryTrack, _, cx| {
                        s.add_to_set(track.0, i, false);
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                            more(s, e.position);
                            cx.notify();
                        }),
                    )
                    .child(
                        row()
                            .id(("playlist", i))
                            .debug_selector(|| format!("playlist-{i}"))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .pl_2()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .when(active, |r| {
                                r.text_color(rgb(HOT)).font_weight(FontWeight::SEMIBOLD)
                            })
                            .hover(|r| r.text_color(rgb(HOT)))
                            .child(div().truncate().flex_1().child(list.title.clone()))
                            .child(small(list.order.len().to_string()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if s.lib.active != i {
                                    s.lib.active = i;
                                    s.queue_scroll.set_offset(Default::default());
                                    s.set_pos = None;
                                    s.changed();
                                }
                                s.mode(Mode::Set);
                                cx.notify();
                            })),
                    )
                    .child(
                        row()
                            .id(("playlist-options", i))
                            .debug_selector(|| format!("options-{i}"))
                            .w(px(27.))
                            .h_full()
                            .cursor_pointer()
                            .justify_center()
                            .rounded_md()
                            .hover(|r| r.bg(rgb(LINE)))
                            .child("⋯")
                            .on_click(cx.listener(move |s, e: &gpui::ClickEvent, _, cx| {
                                more(s, e.position());
                                cx.notify();
                            })),
                    ),
            );
        }
        col()
            .pt_2()
            .border_t_1()
            .border_color(rgb(LINE))
            .gap_2()
            .flex_shrink_0()
            .child(
                row().child(label("ПЛЕЙЛИСТЫ")).child(space()).child(
                    button(cx, "new-playlist", "+ Создать", false, |s, _| {
                        s.new_playlist(None)
                    })
                    .debug_selector(|| "new-playlist".to_owned())
                    .h(px(24.))
                    .px_1()
                    .when(self.working || self.read_only, |b| b.opacity(0.5)),
                ),
            )
            .child(lists)
    }

    pub(super) fn playlist_picker(&self, song: usize, cx: &Context<Self>) -> Div {
        let mut lists = col()
            .id("playlist-picker")
            .max_h(px(292.))
            .overflow_y_scroll()
            .gap_1();
        if self.lib.playlists.is_empty() {
            lists = lists.child(small(
                "Плейлистов пока нет. Создайте первый, и песня сразу попадёт в него.",
            ));
        }
        for (i, list) in self.lib.playlists.iter().enumerate() {
            let full = list.order.len() >= 128;
            lists = lists.child(
                row()
                    .id(("target", i))
                    .debug_selector(|| format!("target-{i}"))
                    .px_3()
                    .py_2()
                    .flex_shrink_0()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(LINE))
                    .when(!full, |r| {
                        r.cursor_pointer()
                            .hover(|r| r.bg(rgb(SOFT)).border_color(rgb(HOT)))
                    })
                    .when(full, |r| r.opacity(0.55))
                    .child(div().flex_1().truncate().child(list.title.clone()))
                    .child(small(if full {
                        "Заполнен · 128".into()
                    } else {
                        format!("{} / 128", list.order.len())
                    }))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if !full {
                            s.add_to_set(song, i, false);
                            cx.notify();
                        }
                    })),
            );
        }
        col()
            .gap_3()
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.lib.songs[song].title.clone()),
            )
            .child(lists)
    }

    pub(super) fn context_menu(
        &self,
        i: usize,
        playlist: bool,
        position: gpui::Point<Pixels>,
        cx: &Context<Self>,
    ) -> Div {
        let item = |name: &'static str, destructive: bool| {
            row()
                .id(name)
                .debug_selector(|| name.to_owned())
                .h(px(32.))
                .px_2()
                .rounded_md()
                .cursor_pointer()
                .when(destructive, |e| e.text_color(rgb(DANGER)))
                .hover(move |e| {
                    if destructive {
                        e.bg(rgb(0xffeeea))
                    } else {
                        e.bg(rgb(SOFT)).text_color(rgb(HOT))
                    }
                })
                .child(name)
        };
        let title = if playlist {
            &self.lib.playlists[i].title
        } else {
            &self.lib.songs[i].title
        };
        let menu = col()
            .w(px(272.))
            .p_1()
            .rounded_lg()
            .shadow_lg()
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(WHITE))
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.dialog = None;
                cx.notify();
            }))
            .child(label(title.clone()).truncate().px_2().py_2())
            .child(
                item("Переименовать…", false).on_click(cx.listener(move |s, _, _, cx| {
                    s.dialog = Some(if playlist {
                        Dialog::EditTitle(
                            TitleTarget::Playlist(i),
                            TitleInput::new(s.lib.playlists[i].title.clone()),
                        )
                    } else {
                        Dialog::EditTitle(
                            TitleTarget::Song(i),
                            TitleInput::new(s.lib.songs[i].title.clone()),
                        )
                    });
                    cx.notify();
                })),
            )
            .when(!playlist, |m| {
                m.child(item("Добавить в плейлист…", false).on_click(cx.listener(
                    move |s, _, _, cx| {
                        s.dialog = Some(Dialog::PickPlaylist(i));
                        cx.notify();
                    },
                )))
            })
            .child(div().h(px(1.)).bg(rgb(LINE)).my_1())
            .child(
                item(
                    if playlist {
                        "Удалить плейлист…"
                    } else {
                        "Удалить из библиотеки…"
                    },
                    true,
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.dialog = Some(if playlist {
                        Dialog::DeletePlaylist(i)
                    } else {
                        Dialog::Delete(i)
                    });
                    cx.notify();
                })),
            );
        div().absolute().inset_0().size_full().occlude().child(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.))
                .child(menu),
        )
    }

    pub(super) fn edit_library<T>(
        &mut self,
        edit: impl FnOnce(&mut Library) -> Result<T>,
    ) -> Option<T> {
        if self.working || self.read_only {
            return None;
        }
        self.dialog = None;
        match self.lib.edit(&self.root, edit) {
            Ok(value) => {
                self.dirty = None;
                self.error = false;
                self.message.clear();
                Some(value)
            }
            Err(e) => {
                self.fail(format!("Не удалось изменить библиотеку. {e:#}"));
                None
            }
        }
    }

    pub(super) fn add_to_set(&mut self, i: usize, target: usize, select: bool) {
        if self.edit_library(|lib| lib.add_to_set(i, target)).is_some() {
            if select {
                self.set_pos = Some(self.lib.order().len() - 1);
            }
            self.added_message(i, target, self.lib.playlists[target].order.len());
        }
    }

    pub(super) fn added_message(&mut self, i: usize, target: usize, position: usize) {
        let list = &self.lib.playlists[target];
        self.message = format!(
            "Добавлено в «{}» · {} · {}",
            list.title, position, self.lib.songs[i].title
        );
    }

    pub(super) fn new_playlist(&mut self, song: Option<usize>) {
        if !self.working && !self.read_only {
            self.dialog = Some(Dialog::EditTitle(
                TitleTarget::NewPlaylist(song),
                TitleInput::new(String::new()),
            ));
        }
    }

    pub(super) fn validate_title(&self, target: TitleTarget, text: &str) -> Result<String> {
        match target {
            TitleTarget::Song(_) => project::checked_title(text).map(str::to_owned),
            TitleTarget::Playlist(i) => self.lib.playlist_title(text, Some(i)),
            TitleTarget::NewPlaylist(_) => self.lib.playlist_title(text, None),
        }
    }

    pub(super) fn apply_title(&mut self) {
        let Some(Dialog::EditTitle(target, input)) = &self.dialog else {
            return;
        };
        let target = *target;
        let Ok(title) = self.validate_title(target, &input.text) else {
            return;
        };
        if self
            .edit_library(|lib| {
                match target {
                    TitleTarget::Song(i) => lib.songs[i].title = title,
                    TitleTarget::Playlist(i) => lib.playlists[i].title = title,
                    TitleTarget::NewPlaylist(song) => lib.create_playlist(&title, song)?,
                }
                Ok(())
            })
            .is_some()
        {
            match target {
                TitleTarget::NewPlaylist(None) => {
                    self.set_pos = None;
                    self.mode(Mode::Set);
                }
                TitleTarget::NewPlaylist(Some(song)) => {
                    self.added_message(song, self.lib.playlists.len() - 1, 1)
                }
                _ => {}
            }
        }
    }

    pub(super) fn delete_playlist(&mut self) {
        let Some(Dialog::DeletePlaylist(i)) = self.dialog else {
            return;
        };
        let active = i == self.lib.active;
        if self
            .edit_library(|lib| {
                lib.delete_playlist(i);
                Ok(())
            })
            .is_some()
            && active
        {
            self.set_pos = None;
            self.queue_scroll.set_offset(Default::default());
        }
    }

    pub(super) fn delete_song(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Delete(i)) = self.dialog else {
            return;
        };
        let current = self.lib.selected == i;
        let dir = self.lib.songs[i].path(&self.root);
        let pos = self.set_pos;
        let Some(next) = self.edit_library(|lib| Ok(lib.remove(i, pos))) else {
            return;
        };
        self.set_pos = next;
        if current {
            self.pause();
            self.audio = None;
            self.frame = 0;
            self.monitor = Monitor::default();
            self.taps.clear();
            if self.lib.songs.is_empty() {
                self.mode = Mode::Tracks;
            }
        }

        // Never discard audio while a saved library record still points at it.
        if !self
            .lib
            .songs
            .iter()
            .any(|song| song.path(&self.root) == dir)
            && let Err(e) = media::discard_copy(&dir)
        {
            self.dialog = Some(Dialog::CopyWarning(format!(
                "Песня удалена из библиотеки. Рабочая копия осталась в папке {}. {e:#}",
                dir.display()
            )));
            return;
        }
        if current && !self.lib.songs.is_empty() {
            self.load(self.lib.selected, None, cx);
        }
    }
}

pub(crate) struct TitleInput {
    pub(super) text: String,
    anchor: usize,
    cursor: usize,
}

impl TitleInput {
    fn new(text: String) -> Self {
        Self {
            cursor: text.len(),
            text,
            anchor: 0,
        }
    }

    fn selection(&self) -> std::ops::Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    fn replace(&mut self, value: &str) {
        let range = self.selection();
        self.cursor = range.start + value.len();
        self.text.replace_range(range, value);
        self.anchor = self.cursor;
    }

    fn move_to(&mut self, pos: usize, extend: bool) {
        self.cursor = pos;
        if !extend {
            self.anchor = pos;
        }
    }

    pub(super) fn edit(&mut self, e: &KeyDownEvent, cx: &mut Context<Studio>) {
        let k = &e.keystroke;
        let key = k.key.as_str();
        let selection = self.selection();
        let shift = k.modifiers.shift;
        let shortcut = k.modifiers.platform || k.modifiers.control;
        let left = self.text[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i);
        let right = self.cursor
            + self.text[self.cursor..]
                .graphemes(true)
                .next()
                .map_or(0, str::len);
        match key {
            "a" if shortcut => {
                self.anchor = 0;
                self.cursor = self.text.len();
            }
            "c" | "x" if shortcut && !selection.is_empty() => {
                cx.write_to_clipboard(ClipboardItem::new_string(self.text[selection].to_owned()));
                if key == "x" {
                    self.replace("");
                }
            }
            "v" if shortcut => {
                if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.replace(&value.lines().collect::<Vec<_>>().join(" "));
                }
            }
            "home" | "left" if shortcut || key == "home" => self.move_to(0, shift),
            "end" | "right" if shortcut || key == "end" => self.move_to(self.text.len(), shift),
            "left" => self.move_to(
                if !shift && !selection.is_empty() {
                    selection.start
                } else {
                    left
                },
                shift,
            ),
            "right" => self.move_to(
                if !shift && !selection.is_empty() {
                    selection.end
                } else {
                    right
                },
                shift,
            ),
            "backspace" | "delete" => {
                if selection.is_empty() {
                    self.anchor = if key == "backspace" { left } else { right };
                }
                self.replace("");
            }
            _ if !shortcut => {
                if let Some(value) = k
                    .key_char
                    .as_deref()
                    .filter(|v| !v.is_empty() && !v.chars().any(char::is_control))
                {
                    self.replace(value);
                }
            }
            _ => {}
        }
    }

    pub(super) fn field(&self, invalid: bool, cx: &Context<Studio>) -> Div {
        let range = self.selection();
        let cursor = self.cursor;
        let text = StyledText::new(format!("{} ", self.text)).with_highlights(
            (!range.is_empty()).then_some((
                range.clone(),
                HighlightStyle {
                    background_color: Some(rgb(0xb3d6ca).into()),
                    ..Default::default()
                },
            )),
        );
        let layout = text.layout().clone();
        let hit = layout.clone();
        div()
            .relative()
            .p_3()
            .text_size(px(16.))
            .line_height(px(22.))
            .border_1()
            .rounded_md()
            .border_color(rgb(if invalid { DANGER } else { HOT }))
            .cursor_text()
            .child(text)
            .when(range.is_empty(), |d| {
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, w, _| {
                            if let Some(origin) = layout.position_for_index(cursor) {
                                w.paint_quad(fill(
                                    Bounds::new(origin, size(px(1.5), px(21.))),
                                    rgb(HOT),
                                ));
                            }
                        },
                    )
                    .absolute()
                    .inset_0()
                    .size_full(),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    if let Some(Dialog::EditTitle(_, input)) = &mut s.dialog {
                        let pos = hit
                            .index_for_position(e.position)
                            .unwrap_or_else(|i| i)
                            .min(input.text.len());
                        input.move_to(input.text.floor_char_boundary(pos), e.modifiers.shift);
                        cx.notify();
                    }
                }),
            )
    }
}
