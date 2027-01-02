use super::*;
use usb::{Connection, Event, HELLO, MIB, Report, Stage, speed};

const ERROR: u32 = 0xb44537;
const AMBER: u32 = 0xa2590a;
const SIZES: [usize; 4] = [1, 16, 64, 256];

#[derive(Default)]
pub(crate) struct DevicePanel {
    ports: Vec<String>,
    selected: Option<String>,
    upload_firmware: Option<&'static str>,
    scanning: bool,
    connection: Option<Connection>,
    connecting: Option<Instant>,
    size_index: usize,
    running: Option<(Arc<usb::Job>, Instant)>,
    report: Option<Report>,
    error: Option<String>,
    details: bool,
    copied: bool,
}

impl DevicePanel {
    fn connected(&self) -> bool {
        self.connection.is_some() && self.connecting.is_none()
    }

    fn set_ports(&mut self, ports: Vec<String>) {
        self.selected = self
            .selected
            .take()
            .filter(|p| ports.contains(p))
            .or_else(|| (ports.len() == 1).then(|| ports[0].clone()));
        self.ports = ports;
    }

    fn disconnect(&mut self) {
        self.upload_firmware = None;
        self.connection = None;
        self.connecting = None;
    }

    fn stop(&self) {
        if let Some((job, _)) = &self.running {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn poll(&mut self) -> bool {
        let Some(connection) = &self.connection else {
            return false;
        };
        match connection.events.try_recv() {
            Ok(Event::Connected) => self.connecting = None,
            Ok(Event::UploadAvailable(version)) => {
                self.disconnect();
                self.upload_firmware = Some(version);
            }
            Ok(Event::Completed(report)) => {
                self.running = None;
                self.report = Some(report);
            }
            Ok(Event::Failed(error)) => {
                self.disconnect();
                self.running = None;
                self.error = Some(error);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.disconnect();
                self.error = Some(if self.running.take().is_some() {
                    "USB_CLOSED · Связь прервана. Удаление /BT17A.TMP не подтверждено. Проверьте карту."
                } else {
                    "USB_CLOSED · Подключитесь заново."
                }.into());
            }
            Err(mpsc::TryRecvError::Empty) => {
                return self.connecting.is_some() || self.running.is_some();
            }
        }
        true
    }

    fn start(&mut self) {
        if !self.connected() || self.running.is_some() {
            return;
        }
        self.report = None;
        self.error = None;
        self.details = false;
        self.copied = false;
        let job = Arc::new(usb::Job::default());
        self.connection
            .as_ref()
            .unwrap()
            .start(SIZES[self.size_index], job.clone());
        self.running = Some((job, Instant::now()));
    }

    fn indicator(&self) -> Div {
        let color = if self.error.is_some() {
            ERROR
        } else if self.connecting.is_some() || self.running.is_some() {
            AMBER
        } else if self.connected() || self.upload_firmware.is_some() {
            HOT
        } else {
            0x9ca6b5
        };
        div().size(px(8.)).rounded_full().bg(rgb(color))
    }
}

impl Drop for DevicePanel {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Studio {
    pub(crate) fn can_quit(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(Dialog::Upload(upload)) = &mut self.dialog
            && !upload.finished()
        {
            upload.cancel(true);
            cx.notify();
            return false;
        }
        if self.device.running.is_some() {
            self.device.stop();
            self.dialog = Some(Dialog::Device);
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn close_device(&mut self) {
        if self.device.running.is_some() {
            self.device.stop();
        } else {
            self.device.disconnect();
            self.dialog = None;
        }
    }

    fn refresh_ports(&mut self, cx: &mut Context<Self>) {
        if self.device.scanning || self.device.connection.is_some() {
            return;
        }
        self.device.upload_firmware = None;
        self.device.scanning = true;
        let task = cx.background_spawn(async { usb::ports() });
        cx.spawn(async move |this, cx| {
            let ports = task.await;
            let _ = this.update(cx, |s, cx| {
                s.device.scanning = false;
                match ports {
                    Ok(ports) => s.device.set_ports(ports),
                    Err(message) => s.device.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn device_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        button(cx, "device", "", self.device.connected(), |s, cx| {
            if !s.working {
                s.dialog = Some(Dialog::Device);
                s.refresh_ports(cx);
            }
        })
        .gap_1()
        .h(px(33.))
        .when(self.working, |b| b.opacity(0.5))
        .debug_selector(|| "device".into())
        .child(
            canvas(
                |_, _, _| {},
                |b, _, w, _| {
                    // Контур штекера USB.
                    for (x, y, width, height) in [
                        (3., 1., 8., 1.),
                        (3., 2., 1., 5.),
                        (10., 2., 1., 5.),
                        (5., 3., 1., 2.),
                        (8., 3., 1., 2.),
                        (1., 6., 12., 1.5),
                        (1., 7., 1.5, 6.),
                        (11.5, 7., 1.5, 6.),
                        (2., 12., 10., 1.5),
                        (6., 13., 2., 3.),
                    ] {
                        box_at(w, b, x, y, width, height, SUB);
                    }
                },
            )
            .w(px(14.))
            .h(px(16.)),
        )
        .child("Устройство")
        .child(self.device.indicator())
    }

    fn connection_panel(&self, cx: &Context<Self>) -> Div {
        let d = &self.device;
        let mut panel = col().gap_2();
        let status = if let Some(start) = d.connecting {
            format!("Подключение · {} с", start.elapsed().as_secs())
        } else if let Some(version) = d.upload_firmware {
            format!("BTrack обнаружен · {version}")
        } else if d.connected() {
            format!("BTrack · Подключён · {HELLO}")
        } else if d.scanning {
            "Поиск портов USB…".into()
        } else {
            "Нет подключения".into()
        };
        let mut head = row()
            .child(d.indicator())
            .child(div().font_weight(FontWeight::SEMIBOLD).child(status))
            .child(space());
        if d.running.is_none() {
            if d.connection.is_some() {
                head = head.child(button(
                    cx,
                    "disconnect",
                    "Отключить",
                    false,
                    |s, _| s.device.disconnect(),
                ));
            } else {
                head = head.child(button(
                    cx,
                    "refresh-ports",
                    "Обновить",
                    false,
                    |s, cx| {
                        s.device.error = None;
                        s.refresh_ports(cx);
                    },
                ));
                let enabled = d.selected.is_some() && !d.scanning;
                head = head.child(
                    button(
                        cx,
                        "connect",
                        if d.upload_firmware.is_some() {
                            "Проверить снова"
                        } else {
                            "Подключить"
                        },
                        d.upload_firmware.is_none(),
                        |s, _| {
                            let d = &mut s.device;
                            if let Some(path) = &d.selected
                                && !d.scanning
                                && d.connection.is_none()
                            {
                                d.upload_firmware = None;
                                d.error = None;
                                d.report = None;
                                d.connecting = Some(Instant::now());
                                d.connection = Some(Connection::connect(path.clone()));
                            }
                        },
                    )
                    .when(!enabled, |b| b.opacity(0.45)),
                );
            }
        }
        panel = panel.child(head);
        if d.connection.is_none() && d.ports.len() > 1 {
            let mut list = col()
                .gap_1()
                .id("port-list")
                .max_h(px(92.))
                .overflow_y_scroll();
            for (i, path) in d.ports.iter().enumerate() {
                let selected = d.selected.as_ref() == Some(path);
                let path = path.clone();
                list = list.child(
                    button(
                        cx,
                        format!("port-{i}"),
                        path.clone(),
                        selected,
                        move |s, _| {
                            s.device.upload_firmware = None;
                            s.device.selected = Some(path.clone());
                            s.device.report = None;
                            s.device.error = None;
                        },
                    )
                    .justify_start()
                    .debug_selector(move || format!("port-{i}")),
                );
            }
            panel = panel.child(small("Выберите USB-порт")).child(list);
        } else if let Some(port) = &d.selected {
            panel = panel.child(small(port.clone()).truncate());
        } else if !d.scanning {
            panel = panel.child(small(
                "Порты USB Serial не найдены. Подключите BTrack по Micro-USB и нажмите «Обновить».",
            ));
        }
        panel
    }

    pub(super) fn device_dialog(&self, cx: &Context<Self>) -> (Div, Div) {
        let d = &self.device;
        let mut body = col().gap_3().child(self.connection_panel(cx));
        let mut actions = row().justify_end();
        if let Some((job, start)) = &d.running {
            let stopping = job.cancel.load(Ordering::Relaxed);
            let total = SIZES[d.size_index] * MIB;
            let elapsed = start.elapsed();
            let snap = job.snapshot();
            let stage = snap.stage;
            let steps = [
                (Stage::Connecting, "Подключение"),
                (Stage::Card, "Проверка карты памяти"),
                (Stage::Writing, "Передача файла"),
                (Stage::Reading, "Обратное чтение"),
                (Stage::Integrity, "Проверка целостности"),
                (Stage::Finishing, "Завершение"),
            ];
            let mut list = col().gap_1().p_3().rounded_md().bg(rgb(PANEL));
            for (i, (step, title)) in steps.into_iter().enumerate() {
                let active = stage == step;
                let mut line =
                    row().child(small(format!("{}   {title}", i + 1)).when(active, |l| {
                        l.font_weight(FontWeight::SEMIBOLD).text_color(rgb(HOT))
                    }));
                if active {
                    line = line
                        .child(space())
                        .child(small(clock(elapsed.as_secs() as usize)));
                }
                list = list.child(line);
            }
            let transfer = matches!(stage, Stage::Writing | Stage::Reading).then_some(snap);
            let pct = transfer.map(|s| s.bytes * 100 / total);
            body = body
                .child(list)
                .child(progress_bar(pct, elapsed.as_secs_f32()));
            if let Some(s) = transfer {
                body = body.child(
                    row()
                        .child(small(format!(
                            "{} из {} МиБ · {}%",
                            number(s.bytes as f64 / MIB as f64),
                            total / MIB,
                            s.bytes * 100 / total
                        )))
                        .child(space())
                        .child(small(rate(s.bytes, s.since.elapsed() + s.allocation)))
                        .child(space())
                        .child(small(format!("Повторы · {}", s.retries))),
                );
            }
            body = body.child(small(if stopping {
                "Остановка… Ждём ответа плеера и подтверждения очистки."
            } else {
                "Не отключайте кабель до завершения проверки."
            }));
            if !matches!(stage, Stage::Integrity | Stage::Finishing) {
                actions = actions.child(
                    button(cx, "stop-usb", "Остановить", false, |s, _| {
                        s.device.stop()
                    })
                    .when(stopping, |b| b.opacity(0.5))
                    .debug_selector(|| "stop-usb".into()),
                );
            } else {
                actions = actions.child(small("Ожидание DONE"));
            }
            return (body, actions);
        }

        if !d.connected() && d.report.is_none() {
            actions = actions.child(button(
                cx,
                "dismiss-usb",
                "Закрыть",
                false,
                |s, _| s.close_device(),
            ));
            if d.upload_firmware.is_some() {
                if let Some((set, title)) = self.upload_target() {
                    let kind = if set { "Плейлист" } else { "Трек" };
                    body = body
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(format!("{kind} · {title}")),
                        )
                        .child(small(
                            "Перед загрузкой Studio проверит карту и запросит подтверждение.",
                        ));
                    actions = actions.child(
                        primary(button(
                            cx,
                            "device-upload",
                            "Загрузить на устройство",
                            false,
                            |s, _| {
                                if s.device.upload_firmware.is_some()
                                    && let Some(path) = s.device.selected.clone()
                                {
                                    s.device.disconnect();
                                    s.open_upload(Some(path));
                                }
                            },
                        ))
                        .debug_selector(|| "device-upload".into()),
                    );
                } else {
                    body=body.child(small("Для загрузки выберите песню в «Дорожках» или откройте непустой плейлист в «Сет-листе»."));
                }
            } else if let Some(error) = &d.error {
                body = body.child(small(error.clone()).text_color(rgb(ERROR)));
            } else {
                body=body.child(small("Studio определит прошивку по приветствию. Подключение не запускает запись на карту."));
            }
            return (body, actions);
        }

        let mut sizes = row().child(label("ДИАГНОСТИКА")).child(space());
        for (i, mib) in SIZES.iter().enumerate() {
            sizes = sizes.child(
                button(
                    cx,
                    format!("usb-{mib}"),
                    format!("{mib} МиБ"),
                    i == d.size_index,
                    move |s, _| {
                        s.device.size_index = i;
                    },
                )
                .debug_selector(move || format!("usb-{mib}")),
            );
        }
        body = body.child(sizes).child(small(format!(
            "{}На microSD будет создан и удалён временный файл /BT17A.TMP.",
            match d.size_index {
                0 => "Быстрая проверка. ",
                3 => "Полный тест скорости. ",
                _ => "",
            }
        )));
        if let Some(error) = &d.error {
            body = body.child(
                div()
                    .rounded_md()
                    .p_2()
                    .bg(rgb(0xffeeea))
                    .text_color(rgb(ERROR))
                    .child(error.clone()),
            );
        }
        if let Some(report) = &d.report {
            body = body.child(results(report, d.details, cx));
            actions = actions
                .child(
                    button(
                        cx,
                        "copy-usb",
                        if d.copied {
                            "Скопировано"
                        } else {
                            "Скопировать отчёт"
                        },
                        false,
                        |s, cx| {
                            if let Some(r) = &s.device.report {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    report_text(r),
                                ));
                                s.device.copied = true;
                            }
                        },
                    )
                    .debug_selector(|| "copy-usb".into()),
                )
                .child(space());
        }
        actions = actions
            .child(button(
                cx,
                "dismiss-usb",
                "Закрыть",
                false,
                |s, _| s.close_device(),
            ))
            .child(
                primary(button(
                    cx,
                    "run-usb",
                    "Запустить тест",
                    false,
                    |s, _| s.device.start(),
                ))
                .when(!d.connected(), |b| b.opacity(0.45))
                .debug_selector(|| "run-usb".into()),
            );
        (
            col().min_h_0().child(
                div()
                    .id("usb-body")
                    .overflow_y_scroll()
                    .max_h(px(388.))
                    .child(body),
            ),
            actions,
        )
    }
}

fn number(value: f64) -> String {
    format!("{value:.2}").replace('.', ",")
}

pub(super) fn rate(size: usize, duration: Duration) -> String {
    format!("{} МБ/с", number(speed(size, duration)))
}

const SLOW: &str = "Скорость записи ниже цели 5,00 МБ/с для 256 МиБ.";

type Metrics = Vec<(&'static str, String)>;

fn metrics(r: &Report) -> (Metrics, Metrics) {
    let summary = vec![
        ("Размер файла", format!("{} МиБ", r.size / MIB)),
        ("Целостность", "Подтверждена".into()),
        ("Скорость записи", rate(r.size, r.write)),
        ("Скорость чтения", rate(r.size, r.read)),
        (
            "Время записи",
            format!("{} с", number(r.write.as_secs_f64())),
        ),
        (
            "Время чтения",
            format!("{} с", number(r.read.as_secs_f64())),
        ),
        ("Повторы записи", r.write_retries.to_string()),
        ("Повторы чтения", r.read_retries.to_string()),
        ("Временный файл", "Удалён".into()),
    ];
    let details = vec![
        ("CRC32 отправленных данных", format!("{:08X}", r.sent)),
        ("CRC32 файла на карте", format!("{:08X}", r.card)),
        ("CRC32 полученных данных", format!("{:08X}", r.received)),
        (
            "Предварительное выделение места",
            format!("{} мкс", r.allocation_us),
        ),
        (
            "Максимальная задержка записи SD",
            format!("{} мкс", r.sd.peak_us),
        ),
        ("Синхронизация и закрытие", format!("{} мкс", r.sd.sync_us)),
        (
            "Суммарное время обработки групп",
            format!("{} мкс", r.sd.total_us),
        ),
        (
            "Принято во время записи SD",
            format!("{} байт", r.sd.prefetched),
        ),
        ("Протокол", HELLO.into()),
    ];
    (summary, details)
}

fn report_text(report: &Report) -> String {
    let (summary, details) = metrics(report);
    let mut text = String::from("BTrack Studio · Проверка USB пройдена\n");
    if report.slow() {
        text.push_str(SLOW);
        text.push('\n');
    }
    for (name, value) in summary.into_iter().chain(details) {
        text.push_str(&format!("{name} — {value}\n"));
    }
    text
}

fn results(report: &Report, expanded: bool, cx: &Context<Studio>) -> Div {
    let (summary, details) = metrics(report);
    let mut panel = col().gap_1().rounded_md().bg(rgb(PANEL)).p_3().child(
        row()
            .child(
                div()
                    .text_color(rgb(HOT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("✓  Проверка пройдена"),
            )
            .child(space())
            .child(
                button(
                    cx,
                    "usb-details",
                    if expanded {
                        "▴  Подробности"
                    } else {
                        "▾  Подробности"
                    },
                    expanded,
                    |s, _| s.device.details = !s.device.details,
                )
                .debug_selector(|| "usb-details".into()),
            ),
    );
    if report.slow() {
        panel = panel.child(small(SLOW).text_color(rgb(AMBER)));
    }
    let metric = |(name, value): &(&str, String)| {
        row()
            .flex_1()
            .child(small(name.to_string()))
            .child(space())
            .child(
                small(value.clone())
                    .text_color(rgb(TEXT))
                    .font_weight(FontWeight::MEDIUM),
            )
    };
    for pair in summary.chunks(2) {
        let mut line = row().gap_5().child(metric(&pair[0]));
        line = line.child(pair.get(1).map_or_else(space, metric));
        panel = panel.child(line);
    }
    if expanded {
        panel = panel.child(div().h(px(1.)).bg(rgb(LINE)).my_1());
        for field in &details {
            panel = panel.child(metric(field).flex_none());
        }
    }
    panel
}

#[gpui::test]
fn device_dialog_controls(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx) = cx.add_window_view(|window, cx| {
        Studio::new(dir.path().into(), mpsc::channel().1, window, cx)
    });
    let click = |cx: &mut gpui::VisualTestContext, id| {
        let pos = cx.debug_bounds(id).expect(id).center();
        cx.simulate_click(pos, Default::default());
    };
    click(cx, "device");
    cx.run_until_parked();
    assert!(cx.debug_bounds("run-usb").is_none());
    view.update(cx, |s, cx| {
        assert!(matches!(s.dialog, Some(Dialog::Device)));
        assert!(s.device.running.is_none());
        assert_eq!(SIZES[s.device.size_index], 1);
        s.device.set_ports(vec!["A".into(), "B".into()]);
        assert!(s.device.selected.is_none());
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "port-1");
    let (connection, tx) = usb::tests::test_connection();
    view.update(cx, |s, cx| {
        assert_eq!(s.device.selected.as_deref(), Some("B"));
        s.device.connection = Some(connection);
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "usb-256");
    view.read_with(cx, |s, _| assert_eq!(SIZES[s.device.size_index], 256));
    click(cx, "run-usb");
    click(cx, "stop-usb");
    cx.simulate_keystrokes("escape");
    view.update(cx, |s, cx| {
        assert!(matches!(s.dialog, Some(Dialog::Device)));
        assert!(
            s.device
                .running
                .as_ref()
                .unwrap()
                .0
                .cancel
                .load(Ordering::Relaxed)
        );
        tx.send(Event::Failed("ABORTED".into())).unwrap();
        s.tick(cx);
        assert!(s.device.running.is_none() && !s.device.connected());
        s.device.error = None;
        s.device.report = Some(usb::tests::slow_report());
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "usb-details");
    click(cx, "copy-usb");
    view.read_with(cx, |s, cx| {
        assert!(s.device.details && s.device.copied);
        let text = cx.read_from_clipboard().unwrap().text().unwrap();
        assert!(text.contains(SLOW) && text.contains(HELLO) && text.contains("4,47 МБ/с"));
        assert_eq!(text.matches("CBF43926").count(), 3);
    });
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |s, _| assert!(s.dialog.is_none()));
}

#[gpui::test]
fn player_offers_upload_without_a_diagnostic_test(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (connection, tx) = usb::tests::test_connection();
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut s = Studio::new(dir.path().into(), mpsc::channel().1, window, cx);
        s.lib.songs.push(Song {
            id: 1,
            title: "Песня".into(),
            frames: 1024,
            stems: false,
            mix: Default::default(),
        });
        s.audio = Some(Arc::new(Audio::new(vec![[0.; 2]; 1024], vec![])));
        s.dialog = Some(Dialog::Device);
        s.device.set_ports(vec!["PTY".into()]);
        s.device.connection = Some(connection);
        tx.send(Event::UploadAvailable("BT17C/1")).unwrap();
        s.device.poll();
        s
    });
    assert!(cx.debug_bounds("run-usb").is_none());
    let pos = cx.debug_bounds("device-upload").unwrap().center();
    cx.simulate_click(pos, Default::default());
    view.read_with(cx, |s, _| {
        assert!(s.device.connection.is_none());
        assert!(matches!(&s.dialog,Some(Dialog::Upload(u)) if u.title=="Песня"));
    });
}
