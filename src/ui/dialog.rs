use super::*;

impl TempoInput {
    pub(super) fn new(bpm: f64) -> Self {
        Self {
            text: format!("{bpm:.2}").replace('.', ","),
            selected: true,
        }
    }

    fn edit(&mut self, key: &str, typed: Option<&str>) {
        match key {
            "backspace" | "delete" => {
                if self.selected {
                    self.text.clear();
                } else {
                    self.text.pop();
                }
                self.selected = false;
            }
            "right" | "end" => self.selected = false,
            _ if self.selected => {
                let mut next = String::new();
                append_tempo(&mut next, key, typed);
                if !next.is_empty() {
                    self.text = next;
                    self.selected = false;
                }
            }
            _ => append_tempo(&mut self.text, key, typed),
        }
    }
}

fn append_tempo(text: &mut String, key: &str, typed: Option<&str>) {
    // On non-Latin layouts the physical decimal key and its character differ.
    let value = typed.unwrap_or(key);
    if matches!(value, "," | "." | "б" | "ю")
        || matches!(key, "," | "." | "comma" | "period" | "decimal")
    {
        if !text.is_empty() && !text.contains([',', '.']) {
            text.push(',');
        }
    } else if value.len() == 1 && value.as_bytes()[0].is_ascii_digit() && text.len() < 6 {
        text.push_str(value);
    }
}

pub(super) fn tempo_value(input: &str) -> Option<f64> {
    let (whole, frac) = input.split_once(['.', ',']).unwrap_or((input, ""));
    if whole.len() > 3
        || frac.len() > 2
        || !whole
            .bytes()
            .chain(frac.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    input
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| (30.0..=300.0).contains(v))
}

impl Studio {
    fn apply_bpm(&mut self) {
        let Some(Dialog::Tempo(input)) = &self.dialog else {
            return;
        };
        if let Some(bpm) = tempo_value(&input.text) {
            self.lib.songs[self.lib.selected].mix.bpm = bpm;
            self.dialog = None;
            self.taps.clear();
            self.changed();
        }
    }

    fn close_copy_warning(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        if self.audio.is_none() && !self.lib.songs.is_empty() {
            self.load(self.lib.selected, None, cx);
        }
    }

    pub(super) fn dialog_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if key == "escape" && matches!(self.dialog, Some(Dialog::CopyWarning(_))) {
            self.close_copy_warning(cx);
        } else if key == "escape" && !matches!(self.dialog, Some(Dialog::Busy(..))) {
            self.dialog = None;
        } else if let Some(Dialog::EditTitle(_, input)) = &mut self.dialog {
            match key {
                "enter" | "return" => self.apply_title(),
                _ => input.edit(e, cx),
            }
        } else if let Some(Dialog::Tempo(input)) = &mut self.dialog {
            match key {
                "enter" | "return" => self.apply_bpm(),
                "a" if e.keystroke.modifiers.platform => input.selected = true,
                _ => input.edit(key, e.keystroke.key_char.as_deref()),
            }
        }
    }

    pub(super) fn modal(&self, cx: &Context<Self>) -> Div {
        let mut body = col().gap_3();
        let mut actions = row().justify_end();
        let close = |name| button(cx, "dismiss", name, false, |s, _| s.dialog = None);
        let title;
        let mut accent = HOT;
        match self.dialog.as_ref().unwrap() {
            Dialog::SongMenu(i, position) => return self.context_menu(*i, false, *position, cx),
            Dialog::PlaylistMenu(i, position) => return self.context_menu(*i, true, *position, cx),
            Dialog::PickPlaylist(i) => {
                title = "Добавить в плейлист";
                let i = *i;
                body = self.playlist_picker(i, cx);
                actions = actions.child(close("Отмена")).child(
                    button(
                        cx,
                        "create-and-add",
                        "+ Создать плейлист",
                        true,
                        move |s, _| s.new_playlist(Some(i)),
                    )
                    .debug_selector(|| "create-and-add".to_owned()),
                );
            }
            Dialog::EditTitle(target, input) => {
                let (heading, hint, action) = match target {
                    TitleTarget::Song(_) => (
                        "Переименовать песню",
                        "Название изменится в библиотеке и во всех плейлистах.",
                        "Сохранить",
                    ),
                    TitleTarget::Playlist(_) => (
                        "Переименовать плейлист",
                        "Порядок песен и настройка AUTO сохранятся.",
                        "Сохранить",
                    ),
                    TitleTarget::NewPlaylist(None) => (
                        "Создать плейлист",
                        "Введите название нового плейлиста.",
                        "Создать",
                    ),
                    TitleTarget::NewPlaylist(Some(_)) => (
                        "Создать плейлист",
                        "Выбранная песня станет первой в плейлисте.",
                        "Создать и добавить",
                    ),
                };
                title = heading;
                let error = self.validate_title(*target, &input.text).err();
                let visible_error = error.as_ref().filter(|_| !input.text.is_empty());
                body = body.child(input.field(visible_error.is_some(), cx)).child(
                    if let Some(e) = visible_error {
                        small(e.to_string()).text_color(rgb(0xb44537))
                    } else {
                        small(hint)
                    },
                );
                actions = actions.child(close("Отмена")).child(
                    primary(button(cx, "apply-title", action, false, |s, _| {
                        s.apply_title()
                    }))
                    .when(error.is_some(), |b| b.opacity(0.45)),
                );
            }
            Dialog::DeletePlaylist(i) => {
                title = "Удалить плейлист?";
                accent = 0xb44537;
                let list = &self.lib.playlists[*i];
                body = body.child(div().font_weight(FontWeight::SEMIBOLD).child(list.title.clone()))
                    .child(small(format!("Позиций в плейлисте — {}. Все песни останутся в библиотеке и других плейлистах.", list.order.len())));
                actions = actions.child(close("Отмена")).child(
                    primary(button(
                        cx,
                        "delete-playlist",
                        "Удалить",
                        false,
                        |s, _| s.delete_playlist(),
                    ))
                    .debug_selector(|| "confirm-delete-playlist".to_owned())
                    .bg(rgb(accent))
                    .border_color(rgb(accent)),
                );
            }
            Dialog::Delete(i) => {
                title = "Удалить песню из библиотеки?";
                accent = 0xb44537;
                let count = self
                    .lib
                    .playlists
                    .iter()
                    .flat_map(|p| &p.order)
                    .filter(|&item| item == i)
                    .count();
                body = body
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(self.lib.songs[*i].title.clone()))
                    .when(count > 0, |d| d.child(small(format!(
                        "Песня исчезнет из всех плейлистов. Всего будет удалено позиций — {count}."
                    ))))
                    .child(small(if cfg!(target_os = "macos") {
                        "Рабочая копия и стемы переместятся в Корзину. Исходный файл останется на месте."
                    } else {
                        "Рабочая копия и стемы будут перемещены в архив. Исходный файл останется на месте."
                    }));
                actions = actions.child(close("Отмена")).child(
                    primary(button(
                        cx,
                        "delete-song",
                        "Удалить",
                        false,
                        Studio::delete_song,
                    ))
                    .debug_selector(|| "confirm-delete".to_owned())
                    .bg(rgb(accent))
                    .border_color(rgb(accent)),
                );
            }
            Dialog::CopyWarning(message) => {
                title = "Не удалось переместить рабочую копию";
                accent = 0xa2590a;
                body = body.child(message.clone());
                actions = actions.child(button(
                    cx,
                    "close-warning",
                    "Закрыть",
                    false,
                    Studio::close_copy_warning,
                ));
            }
            Dialog::Tempo(input) => {
                title = "Темп песни";
                let text = &input.text;
                let valid = tempo_value(text).is_some();
                body = body
                    .child(small(
                        "Введите значение от 30 до 300 BPM с точностью до сотых.",
                    ))
                    .child(
                        row()
                            .p_3()
                            .border_1()
                            .border_color(rgb(if valid || text.is_empty() {
                                HOT
                            } else {
                                0xb44537
                            }))
                            .rounded_md()
                            .child(
                                div()
                                    .flex_1()
                                    .id("tempo-value")
                                    .cursor_text()
                                    .child(
                                        div()
                                            .text_size(px(22.))
                                            .px_1()
                                            .when(input.selected, |v| {
                                                v.bg(rgb(SOFT)).text_color(rgb(HOT))
                                            })
                                            .child(if input.selected {
                                                text.clone()
                                            } else {
                                                format!("{text}│")
                                            }),
                                    )
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Some(Dialog::Tempo(input)) = &mut s.dialog {
                                            input.selected = false;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(button(cx, "decimal", "Запятая", false, |s, _| {
                                if let Some(Dialog::Tempo(input)) = &mut s.dialog {
                                    input.edit(",", None);
                                }
                            }))
                            .child(small("BPM")),
                    )
                    .child(small(
                        "Точка и запятая работают одинаково. Enter применяет темп.",
                    ));
                actions = actions.child(close("Отмена")).child(
                    primary(button(
                        cx,
                        "apply-tempo",
                        "Применить",
                        false,
                        |s, _| s.apply_bpm(),
                    ))
                    .when(!valid, |b| b.opacity(0.45)),
                );
            }
            Dialog::Settings => {
                title = "Настройки экспорта";
                let song = self.song().unwrap();
                body = body.child(
                    small(format!(
                        "{}   ·   {}   ·   44,1 кГц",
                        song.title,
                        clock(song.seconds())
                    ))
                    .truncate(),
                );
                for (action, name, hint) in [
                    (
                        FileAction::Song,
                        "BTrack  ·  Песня",
                        "Многоканальный WAV и маршруты выбранной песни".to_string(),
                    ),
                    (
                        FileAction::Set,
                        "BTrack  ·  Выбранный плейлист",
                        self.lib.playlist().map_or_else(
                            || "Сначала создайте плейлист".into(),
                            |p| format!("{} · {} позиций", p.title, p.order.len()),
                        ),
                    ),
                    (
                        FileAction::Wav,
                        "Стерео WAV",
                        "Общий микс без клика и партий только в PH".to_string(),
                    ),
                ] {
                    let unavailable = action == FileAction::Set && self.lib.order().is_empty();
                    let selected = action == self.format;
                    body = body.child(
                        row()
                            .gap_3()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(if selected { HOT } else { LINE }))
                            .bg(rgb(if selected { SOFT } else { WHITE }))
                            .id(name)
                            .when(!unavailable, |e| {
                                e.cursor_pointer().hover(|e| e.border_color(rgb(HOT)))
                            })
                            .when(unavailable, |e| e.opacity(0.55))
                            .child(div().text_color(rgb(HOT)).child(if selected {
                                "●"
                            } else {
                                "○"
                            }))
                            .child(
                                col()
                                    .gap_1()
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                                    .child(small(hint)),
                            )
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if !unavailable {
                                    s.format = action;
                                    cx.notify();
                                }
                            })),
                    );
                }
                body = body.child(small("При перегрузке уровень копии снизится автоматически. Микс в проекте сохранит ваши настройки."))
                    .child(small(if self.format==FileAction::Wav {"В выбранной папке появится новый файл «Песня - Mix.wav»."}else{"Выберите папку, в которой ещё нет каталога BTRACK."}));
                actions = actions.child(close("Отмена")).child(primary(button(
                    cx,
                    "choose-dir",
                    "Выбрать папку и экспортировать…",
                    false,
                    |s, cx| s.prompt(s.format, cx),
                )));
            }
            Dialog::Busy(action, progress, since) => {
                title = match action {
                    FileAction::Load(i) => {
                        if since.elapsed() < Duration::from_millis(150) {
                            return div().absolute().inset_0().size_full().occlude();
                        }
                        body = body.child(div().truncate().child(self.lib.songs[*i].title.clone()));
                        "Загрузка песни"
                    }
                    FileAction::Import => "Импорт песни",
                    _ => "Экспорт",
                };
                let (stage, pct) = progress.read();
                let elapsed = since.elapsed().as_secs_f32();
                body = body
                    .child(
                        row()
                            .child(div().flex_1().truncate().child(if stage.is_empty() {
                                "Подготовка…".to_string()
                            } else {
                                stage
                            }))
                            .child(small(format!(
                                "{}   {}",
                                pct.map_or(String::new(), |n| format!("{n}%")),
                                clock(elapsed as usize)
                            ))),
                    )
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |b, _, w, _| {
                                let width = f32::from(b.size.width);
                                box_at(w, b, 0., 0., width, 6., LINE);
                                let (x, len) = match pct {
                                    Some(n) => (0., width * n as f32 / 100.),
                                    None => {
                                        (width * 0.38 * (1. - (elapsed * 4.).cos()), width * 0.24)
                                    }
                                };
                                box_at(w, b, x, 0., len, 6., HOT);
                            },
                        )
                        .h(px(6.))
                        .w_full(),
                    )
                    .child(small(
                        "Обработка идёт на этом компьютере. Окно можно скрыть.",
                    ));
            }
            Dialog::Done(path, report) => {
                title = if report.warnings.is_empty() {
                    "Экспорт завершён"
                } else {
                    "Экспорт завершён с предупреждением"
                };
                body = body
                    .child(label("СОХРАНЕНО"))
                    .child(div().child(path.display().to_string()));
                if !report.warnings.is_empty() {
                    accent = 0xa2590a;
                    let mut list = col()
                        .gap_2()
                        .id("warning-list")
                        .overflow_y_scroll()
                        .max_h(px(165.));
                    for warning in &report.warnings {
                        list = list.child(
                            div()
                                .flex_shrink_0()
                                .p_3()
                                .rounded_md()
                                .bg(rgb(0xfff3de))
                                .text_color(rgb(0x824108))
                                .child(warning.clone()),
                        );
                    }
                    body=body.child(list).child(small("Перегрузка устранена в копии. Чтобы изменить баланс, снизьте уровень указанной партии или посылов на выход и повторите экспорт в новую папку."));
                }
                let output = path.clone();
                actions = actions
                    .child(button(
                        cx,
                        "reveal",
                        "Показать в папке",
                        false,
                        move |_, cx| cx.reveal_path(&output),
                    ))
                    .child(primary(close("Готово")));
            }
            Dialog::Failed(action, message) => {
                accent = 0xb44537;
                title = match action {
                    FileAction::Load(_) => "Не удалось открыть песню",
                    FileAction::Import => "Не удалось импортировать песню",
                    _ => "Не удалось экспортировать",
                };
                body = body.child(
                    div()
                        .rounded_md()
                        .p_3()
                        .bg(rgb(0xffeeea))
                        .text_color(rgb(accent))
                        .child(message.clone()),
                );
                actions = actions.child(close("Закрыть"));
                if let FileAction::Load(i) = *action {
                    body = body.child(small(format!(
                        "Проверьте доступ к файлам песни «{}» в библиотеке.",
                        self.lib.songs[i].title
                    )));
                    actions = actions.child(primary(button(
                        cx,
                        "retry-load",
                        "Повторить",
                        false,
                        move |s, cx| s.load(i, None, cx),
                    )));
                } else if *action == FileAction::Import {
                    body=body.child(small("Проверьте файл и доступ к нему. Поддерживаются WAV и MP3, моно и стерео, 44,1 или 48 кГц."));
                    actions = actions.child(primary(button(
                        cx,
                        "retry-file",
                        "Выбрать файл…",
                        false,
                        |s, cx| {
                            s.dialog = None;
                            s.prompt(FileAction::Import, cx)
                        },
                    )));
                } else {
                    body=body.child(small("Проверьте настройки выходов, свободное место и доступ к папке. Уже сохранённые файлы не заменяются."));
                    actions = actions.child(primary(button(
                        cx,
                        "retry-export",
                        "К настройкам",
                        false,
                        |s, _| s.dialog = Some(Dialog::Settings),
                    )));
                }
            }
        }
        let busy = matches!(self.dialog, Some(Dialog::Busy(..)));
        div()
            .absolute()
            .inset_0()
            .size_full()
            .occlude()
            .bg(rgba(0x17253577))
            .flex()
            .items_center()
            .justify_center()
            .child(
                col()
                    .w(px(500.))
                    .max_h(px(560.))
                    .p_6()
                    .gap_4()
                    .rounded_xl()
                    .bg(rgb(WHITE))
                    .shadow_lg()
                    .child(
                        div()
                            .text_size(px(19.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(accent))
                            .child(title),
                    )
                    .child(body)
                    .when(!busy, |d| {
                        d.child(actions.pt_3().border_t_1().border_color(rgb(LINE)))
                    }),
            )
    }
}

#[test]
fn current_tempo_is_selected_and_replaceable() {
    let mut field = TempoInput::new(105.47);
    assert_eq!(field.text, "105,47");
    assert!(field.selected);
    assert_eq!(tempo_value(&field.text), Some(105.47));
    for key in ["9", "8", ".", "0", "6"] {
        field.edit(key, None);
    }
    assert_eq!(tempo_value(&field.text), Some(98.06));
    let mut whole = TempoInput::new(120.);
    assert_eq!(whole.text, "120,00");
    whole.edit("right", None);
    whole.edit("backspace", None);
    whole.edit("3", None);
    assert_eq!(tempo_value(&whole.text), Some(120.03));
}

#[test]
fn accepts_decimal_bpm() {
    for (key, typed) in [
        (",", Some("б")),
        ("period", None),
        ("7", Some(".")),
        (".", Some("ю")),
    ] {
        let mut text = String::from("105");
        append_tempo(&mut text, key, typed);
        append_tempo(&mut text, "4", None);
        append_tempo(&mut text, "7", None);
        assert_eq!(tempo_value(&text), Some(105.47));
    }
    assert_eq!(tempo_value("105,05"), Some(105.05));
    assert_eq!(tempo_value("98.17"), Some(98.17));
    for invalid in ["", "56.789", "90.1.1", "1e2", "301", "29.99"] {
        assert_eq!(tempo_value(invalid), None);
    }
}
