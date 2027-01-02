use super::*;
use usb::upload::{State, Upload};

impl Studio {
    pub(super) fn upload_target(&self) -> Option<(bool, String)> {
        if self.working || self.audio.is_none() {
            return None;
        }
        if self.mode == Mode::Set {
            let list = self.lib.playlist()?;
            return (!list.order.is_empty()).then(|| (true, list.title.clone()));
        }
        Some((false, self.song()?.title.clone()))
    }

    pub(super) fn open_upload(&mut self, port: Option<String>) {
        if let Some((set, title)) = self.upload_target() {
            self.pause();
            self.dialog = Some(Dialog::Upload(Box::new(Upload::start(
                self.root.clone(),
                self.lib.clone(),
                set,
                title,
                port,
            ))));
        }
    }

    pub(super) fn upload_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        button(cx, "upload", "", false, |s, _| {
            if s.dialog.is_none() {
                s.open_upload(None);
            }
        })
        .gap_2()
        .h(px(33.))
        .px_3()
        .when(self.upload_target().is_none(), |b| b.opacity(0.45))
        .debug_selector(|| "upload".into())
        .child(
            canvas(
                |_, _, _| {},
                |b, _, w, _| {
                    // Стрелка над приёмным лотком.
                    for i in 0..5 {
                        let y = i as f32;
                        for x in [6. - y, 6. + y] {
                            box_at(w, b, x, y, 2., 2., HOT);
                        }
                    }
                    for (x, y, width, height) in [
                        (6., 1., 2., 9.),
                        (0., 9., 1.5, 5.),
                        (12.5, 9., 1.5, 5.),
                        (1., 12.5, 12., 1.5),
                    ] {
                        box_at(w, b, x, y, width, height, HOT);
                    }
                },
            )
            .size(px(14.)),
        )
        .child("Загрузить на устройство")
    }

    pub(super) fn close_upload(&mut self) {
        if let Some(Dialog::Upload(u)) = &mut self.dialog {
            if u.finished() {
                self.dialog = None;
            } else if !u.stopping() {
                u.cancel(false);
            }
        }
    }
}

fn amount(n: usize) -> String {
    if n == 0 {
        return "0 Б".into();
    }
    for (unit, scale) in [("ГБ", 1_000_000_000), ("МБ", 1_000_000), ("КБ", 1_000)] {
        if n >= scale {
            return format!("{:.1} {unit}", n as f64 / scale as f64).replace('.', ",");
        }
    }
    format!("{n} Б")
}

fn field(name: &'static str, value: impl ToString) -> Div {
    row().child(small(name)).child(space()).child(
        div()
            .font_weight(FontWeight::MEDIUM)
            .child(value.to_string()),
    )
}

pub(super) fn dialog(u: &Upload, cx: &Context<Studio>) -> (&'static str, Div, Div) {
    let mut title = "Загрузить на устройство";
    let mut body = col().gap_2();
    let mut actions = row().justify_end();
    let cancel = |name| {
        button(cx, "close-upload", name, false, |s, _| s.close_upload())
            .debug_selector(|| "close-upload".into())
    };
    let subject = col()
        .gap_1()
        .child(label(if u.set {
            "ПЛЕЙЛИСТ"
        } else {
            "ТРЕК"
        }))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(15.))
                .truncate()
                .child(u.title.clone()),
        );
    let elapsed = u.start.elapsed().as_secs_f32();
    let state = u.state();
    if u.stopping() || u.closing {
        return (
            title,
            body.child(subject)
                .child(progress_bar(None, elapsed))
                .child(small("Завершаю текущий запрос и закрываю порт…")),
            actions,
        );
    }
    match state {
        State::Ready(path, plan, confirm) => {
            body = body
                .child(
                    row()
                        .child(div().size(px(8.)).rounded_full().bg(rgb(HOT)))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("BTrack подключён"),
                        )
                        .child(space())
                        .child(small(format!("USB Serial · {}", plan.firmware))),
                )
                .child(small(path).truncate())
                .child(field("Свободно на карте", amount(plan.free_bytes as usize)))
                .child(field("Треков на устройстве", plan.tracks))
                .child(field("Плейлистов на устройстве", plan.playlists))
                .child(div().h(px(1.)).bg(rgb(LINE)).my_1())
                .child(subject);
            if u.set {
                body = body
                    .child(field("Позиций в плейлисте", u.positions))
                    .child(field(
                        "Плейлист",
                        if plan.new_lists == 0 {
                            "Уже на устройстве"
                        } else {
                            "Новый"
                        },
                    ));
            }
            body = body
                .child(field("Уникальных треков", plan.have + plan.new_tracks))
                .child(field("Новых треков", plan.new_tracks))
                .child(field("Уже на устройстве", plan.have))
                .child(field("Объём загрузки", amount(plan.bytes)));
            for warning in u.warnings() {
                body = body.child(small(warning).text_color(rgb(0xa2590a)));
            }
            actions = actions.child(cancel("Отмена")).child(
                primary(button(
                    cx,
                    "confirm-upload",
                    "Загрузить",
                    false,
                    move |_, _| {
                        let _ = confirm.send(());
                    },
                ))
                .debug_selector(|| "confirm-upload".into()),
            );
        }
        State::Sending(plan, stats, start) => {
            title = "Загрузка на BTrack";
            body = body.child(subject);
            if stats.track > 0 {
                body = body
                    .child(small(format!(
                        "Трек {} из {}",
                        stats.track, plan.new_tracks
                    )))
                    .child(div().truncate().child(stats.title.clone()));
            }
            let pct = (plan.bytes > 0)
                .then(|| ((stats.written + stats.verified) * 100 / (plan.bytes * 2)).min(99));
            body = body
                .child(
                    row()
                        .child(div().flex_1().child(progress_bar(pct, elapsed)))
                        .when_some(pct, |b, v| b.child(small(format!("{v}%")))),
                )
                .child(div().font_weight(FontWeight::SEMIBOLD).child(stats.stage))
                .child(field(
                    "Передано",
                    format!("{} / {}", amount(stats.written), amount(plan.bytes)),
                ))
                .child(field("Проверено", amount(stats.verified)))
                .child(field(
                    "Скорость записи",
                    device::rate(stats.written, stats.writing),
                ))
                .child(field("Повторов", stats.retries))
                .child(field("Прошло", clock(start.elapsed().as_secs() as usize)));
            if let Some(eta) = stats.remaining(plan.bytes)
                && !eta.is_zero()
            {
                body = body.child(field(
                    "Осталось со сверкой",
                    format!("≈ {} с", eta.as_secs_f64().ceil()),
                ));
            }
            body = body.child(small("Не отключайте кабель до завершения загрузки."));
            actions = actions.child(cancel("Отменить"));
        }
        State::Done(plan, stats) => {
            title = "✓ Загрузка завершена";
            body = body
                .child(subject)
                .child(field("Добавлено треков", plan.new_tracks))
                .child(field("Уже на устройстве", plan.have))
                .child(field("Добавлено плейлистов", plan.new_lists))
                .child(field("Передано", amount(stats.written)));
            if stats.written > 0 {
                body = body.child(field(
                    "Средняя скорость записи",
                    device::rate(stats.written, stats.writing),
                ));
            }
            body = body
                .child(field(
                    "Время загрузки со сверкой",
                    clock(stats.elapsed.as_secs() as usize),
                ))
                .child(small("Целостность файлов проверена").text_color(rgb(HOT)));
            actions = actions.child(primary(cancel("Готово")));
        }
        State::Failed(reason, retry) => {
            title = "Загрузка остановлена";
            let error = div()
                .p_3()
                .rounded_md()
                .bg(rgb(0xffeeea))
                .text_color(rgb(0xb44537))
                .child(reason);
            body = body.child(subject).child(error).child(small(
                "При повторе Studio сверит карту и запросит подтверждение.",
            ));
            actions = actions.child(cancel("Закрыть")).child(primary(button(
                cx,
                "retry-upload",
                "Повторить",
                false,
                move |_, _| {
                    let _ = retry.send(());
                },
            )));
        }
        State::Choose(ports, choose) => {
            body = body
                .child(subject)
                .child(small("Выберите устройство BTrack"));
            for (i, path) in ports.into_iter().enumerate() {
                let choose = choose.clone();
                body = body.child(button(
                    cx,
                    format!("upload-port-{i}"),
                    path.clone(),
                    false,
                    move |_, _| {
                        let _ = choose.send(path.clone());
                    },
                ));
            }
            actions = actions.child(cancel("Отмена"));
        }
        other => {
            let mut pct = None;
            let (stage, detail) = match other {
                State::Connecting => (
                    "Подключение устройства",
                    "Поиск совместимых портов USB Serial…".into(),
                ),
                State::Waiting => (
                    "Подключите BTrack по USB",
                    "Используйте кабель Micro-USB с передачей данных.".into(),
                ),
                State::Preparing => {
                    let (message, value) = u.preparation();
                    pct = value;
                    ("Подготовка аудио", message)
                }
                State::Checking(path) => ("Проверка содержимого карты", path),
                _ => unreachable!(),
            };
            body = body
                .child(subject)
                .child(div().child(stage))
                .child(progress_bar(pct, elapsed))
                .child(small(detail));
            actions = actions.child(cancel("Отмена"));
        }
    }
    (
        title,
        col().min_h_0().child(
            div()
                .id("upload-content")
                .overflow_y_scroll()
                .max_h(px(388.))
                .child(body),
        ),
        actions,
    )
}
