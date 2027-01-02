mod device;
mod dialog;
mod upload;
pub(crate) use device::DevicePanel;
mod drag;
mod library;
use super::*;
use crate::project::{CLICK, MONITORS, NAMES, OUTPUTS, SOURCE, clock};
use gpui::{
    Div, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Render,
    SharedString, Stateful, canvas, div, fill, point, rgb, rgba,
};
pub(crate) use library::TitleInput;
use std::cell::Cell;
use std::rc::Rc;

const BACK: u32 = 0xfafafc;
const PANEL: u32 = 0xf1f3f6;
const LINE: u32 = 0xd9dde3;
const TEXT: u32 = 0x202731;
const SUB: u32 = 0x586579;
const HOT: u32 = 0x096b59;
const SOFT: u32 = 0xdcece7;
const WHITE: u32 = 0xffffff;
const COLORS: [u32; 6] = [0x8556cc, 0xc9513e, 0x317acb, 0x128668, 0xad700a, 0x128668];

// Positive deltas move the waveform to the right, revealing earlier samples.
fn pan_start(start: usize, span: usize, len: usize, dx: f32, width: f32) -> usize {
    let offset = dx as f64 * span as f64 / width.max(1.) as f64;
    (start as f64 - offset)
        .round()
        .clamp(0., (len - span) as f64) as usize
}

fn handle_center(frame: usize, start: usize, span: usize, width: f32) -> Option<(f32, f32)> {
    if !(start..=start + span).contains(&frame) {
        return None;
    }
    let x = (frame - start) as f32 / span as f32 * width;
    Some((x, x.clamp(9., (width - 9.).max(9.))))
}

impl TimelineDrag {
    fn on_handle(
        bounds: Bounds<Pixels>,
        pos: gpui::Point<Pixels>,
        frame: usize,
        start: usize,
        span: usize,
    ) -> bool {
        handle_center(frame, start, span, bounds.size.width.into()).is_some_and(|(_, center)| {
            (f32::from(pos.x - bounds.origin.x) - center).abs() <= 11.
                && pos.y >= bounds.origin.y - px(3.)
        })
    }

    fn frame_at(&self, x: Pixels) -> usize {
        let frac = percent(self.bounds, point(x, self.bounds.origin.y), false);
        self.start + (self.span as f64 * frac as f64).round() as usize
    }

    fn pan_delta(&mut self, x: Pixels) -> Option<f32> {
        let DragKind::Pan { origin, moved } = &mut self.kind else {
            return None;
        };
        let dx = f32::from(x - *origin);
        *moved |= dx.abs() >= 3.;
        moved.then_some(dx)
    }

    fn click_frame(&self) -> Option<usize> {
        match self.kind {
            DragKind::Pan {
                origin,
                moved: false,
            } => Some(self.frame_at(origin)),
            _ => None,
        }
    }
}

fn row() -> Div {
    div().flex().flex_row().items_center().gap_2()
}
fn col() -> Div {
    div().flex().flex_col().min_w_0()
}
fn small(t: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(SUB))
        .child(t.into())
}
fn label(t: impl Into<SharedString>) -> Div {
    small(t)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(11.))
}
fn space() -> Div {
    div().flex_1()
}
fn button(
    cx: &Context<Studio>,
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    active: bool,
    action: impl Fn(&mut Studio, &mut Context<Studio>) + 'static,
) -> Stateful<Div> {
    let id: SharedString = id.into();
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .cursor_pointer()
        .h(px(28.))
        .px_2()
        .rounded_md()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(if active { SOFT } else { WHITE }))
        .border_1()
        .border_color(rgb(if active { 0xb3d6ca } else { LINE }))
        .text_color(rgb(if active { HOT } else { TEXT }))
        .hover(|e| e.border_color(rgb(HOT)))
        .child(text.into())
        .on_click(cx.listener(move |s, _, _, cx| {
            action(s, cx);
            cx.notify()
        }))
}
fn primary(b: Stateful<Div>) -> Stateful<Div> {
    b.bg(rgb(HOT))
        .border_color(rgb(HOT))
        .text_color(rgb(WHITE))
        .h(px(33.))
        .px_3()
}
fn jump_button(cx: &Context<Studio>, end: bool) -> Stateful<Div> {
    let id = if end { "jump-end" } else { "jump-start" };
    button(cx, id, "", false, move |s, _| {
        if end {
            s.jump_to_end();
        } else {
            s.seek(0);
        }
    })
    .w(px(38.))
    .h(px(32.))
    .child(
        canvas(
            |_, _, _| {},
            move |b, _, win, _| {
                let at = |x, y| b.origin + point(px(if end { 16. - x } else { x }), px(y));
                let mut triangle = gpui::PathBuilder::fill();
                triangle.move_to(at(3., 7.));
                triangle.line_to(at(14., 0.));
                triangle.line_to(at(14., 14.));
                triangle.close();
                if let Ok(path) = triangle.build() {
                    win.paint_path(path, rgb(TEXT));
                }
                box_at(win, b, if end { 13. } else { 1. }, 0., 2., 14., TEXT);
            },
        )
        .w(px(16.))
        .h(px(14.)),
    )
}
fn strip_color(i: usize) -> Div {
    div().w(px(4.)).h(px(15.)).rounded_md().bg(rgb(COLORS[i]))
}
fn channel_name(i: usize) -> Div {
    row()
        .gap_1()
        .child(strip_color(i))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(NAMES[i]))
}
fn box_at(w: &mut Window, b: Bounds<Pixels>, x: f32, y: f32, width: f32, height: f32, color: u32) {
    if width > 0. && height > 0. {
        w.paint_quad(fill(
            Bounds::new(b.origin + point(px(x), px(y)), size(px(width), px(height))),
            rgb(color),
        ))
    }
}
fn percent(b: Bounds<Pixels>, pos: gpui::Point<Pixels>, vertical: bool) -> f32 {
    if vertical {
        1. - ((pos.y - b.origin.y) / b.size.height).clamp(0., 1.)
    } else {
        ((pos.x - b.origin.x) / b.size.width).clamp(0., 1.)
    }
}

impl Studio {
    fn mode(&mut self, mode: Mode) {
        self.mode = mode;

        if mode == Mode::Set && self.set_pos.is_none() {
            self.set_pos = self
                .lib
                .order()
                .iter()
                .position(|v| *v == self.lib.selected)
        }
    }
    fn header(&self, compact: bool, cx: &Context<Self>) -> Div {
        let mut modes = row().gap_1().bg(rgb(0xe4e7ec)).rounded_lg().p_1();
        for (n, m) in [
            ("Дорожки", Mode::Tracks),
            ("Микшер", Mode::Mixer),
            ("Сет-лист", Mode::Set),
        ] {
            let selected = self.mode == m;
            modes = modes.child(
                button(cx, n, n, selected, move |s, _| s.mode(m))
                    .px_3()
                    .bg(rgb(if selected { WHITE } else { 0xe4e7ec }))
                    .border_color(rgb(if selected { LINE } else { 0xe4e7ec })),
            )
        }
        let brand = row()
            .gap_1()
            .child(
                row().gap(px(2.)).children(
                    [9., 17., 24., 13., 20., 10.]
                        .into_iter()
                        .map(|h| div().h(px(h)).w(px(3.)).rounded_md().bg(rgb(HOT))),
                ),
            )
            .child(
                div()
                    .pl_1()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .child("BTrack Studio"),
            );
        row()
            .h(px(58.))
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(LINE))
            .px_5()
            .when(!compact, |bar| bar.child(brand))
            .child(space())
            .child(modes)
            .child(space())
            .child(self.device_button(cx))
            .child(
                button(cx, "import", "+  Импорт", false, |s, cx| {
                    s.prompt(FileAction::Import, cx)
                })
                .h(px(33.))
                .when(self.working, |e| e.opacity(0.5)),
            )
            .child(
                primary(button(
                    cx,
                    "export",
                    "↑   Экспорт",
                    false,
                    |s, _| {
                        if s.audio.is_some() && !s.working {
                            s.pause();
                            s.format = if s.mode == Mode::Set && !s.lib.order().is_empty() {
                                FileAction::Set
                            } else {
                                FileAction::Song
                            };
                            s.dialog = Some(Dialog::Settings)
                        }
                    },
                ))
                .when(self.audio.is_none() || self.working, |e| e.opacity(0.45)),
            )
            .child(self.upload_button(cx))
    }
    fn sidebar(&self, cx: &Context<Self>) -> Div {
        let mut songs = col()
            .id("songs")
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .gap_1();
        for (i, song) in self.lib.songs.iter().enumerate() {
            let selected = i == self.lib.selected;
            let targeted = matches!(self.dialog, Some(Dialog::SongMenu(j, _) | Dialog::EditTitle(TitleTarget::Song(j), _) | Dialog::Delete(j) | Dialog::PickPlaylist(j)) if j == i);
            songs = songs.child(
                row()
                    .id(("song", i))
                    .debug_selector(|| format!("library-{i}"))
                    .cursor_pointer()
                    .map(|r| self.draggable(r, drag::LibraryTrack(i), &song.title, true))
                    .flex_shrink_0()
                    .h(px(54.))
                    .p_2()
                    .rounded_md()
                    .when(selected, |e| e.bg(rgb(SOFT)))
                    .when(targeted, |e| e.border_1().border_color(rgb(HOT)))
                    .hover(|e| e.bg(rgb(0xe1e7eb)))
                    .child(
                        div()
                            .size(px(32.))
                            .rounded_md()
                            .bg(rgb(COLORS[i % 5]))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(WHITE))
                            .font_weight(FontWeight::BOLD)
                            .child(format!("{:02}", i + 1)),
                    )
                    .child(
                        col()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(song.title.clone()),
                            )
                            .child(small(format!(
                                "{}  ·  {} BPM",
                                clock(song.seconds()),
                                song.mix.bpm
                            ))),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, event: &MouseDownEvent, _, cx| {
                            if !s.working && !s.read_only && s.timeline_drag.is_none() {
                                s.dialog = Some(Dialog::SongMenu(i, event.position));
                                cx.notify();
                            }
                        }),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.load(i, None, cx);
                        cx.notify()
                    })),
            )
        }
        col()
            .w(px(205.))
            .flex_shrink_0()
            .h_full()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(LINE))
            .p_3()
            .child(
                row()
                    .px_1()
                    .mb_3()
                    .child(label("БИБЛИОТЕКА"))
                    .child(space())
                    .child(small(self.lib.songs.len().to_string())),
            )
            .child(songs)
            .child(self.playlists_panel(cx))
    }
    fn tap(&mut self) {
        let now = Instant::now();
        if self
            .taps
            .last()
            .is_some_and(|t| t.elapsed() > Duration::from_secs(2))
        {
            self.taps.clear()
        }
        self.taps.push(now);
        if self.taps.len() > 6 {
            self.taps.remove(0);
        }
        if self.taps.len() > 1 {
            let b =
                60. * (self.taps.len() - 1) as f64 / now.duration_since(self.taps[0]).as_secs_f64();
            self.lib.songs[self.lib.selected].mix.bpm = b.round().clamp(30., 300.);
            self.changed()
        }
    }
    fn adjust_tempo(&mut self, ratio: f64, delta: f64) {
        let bpm = &mut self.lib.songs[self.lib.selected].mix.bpm;
        *bpm = ((*bpm * ratio + delta) * 100.).round().clamp(3000., 30000.) / 100.;
        self.taps.clear();
        self.changed()
    }
    fn title(&self, cx: &Context<Self>) -> Div {
        let song = self.song().unwrap();
        let m = song.mix;
        let mut r = row()
            .flex_shrink_0()
            .px_4()
            .h(px(69.))
            .bg(rgb(WHITE))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                col()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(18.))
                            .font_weight(FontWeight::BOLD)
                            .child(song.title.clone()),
                    )
                    .child(
                        small(format!(
                            "{}   ·   44,1 кГц   ·   {}",
                            clock(song.seconds()),
                            if song.stems {
                                "4 стема"
                            } else {
                                "Стерео"
                            }
                        ))
                        .truncate(),
                    ),
            );
        if self.job.is_some() {
            r = r.child(button(cx, "cancel", "Отменить", false, |s, _| {
                if let Some(j) = &s.job {
                    j.cancel.store(true, Ordering::Relaxed)
                }
            }));
        } else if !song.stems {
            r = r.child(button(cx, "split", "Разделить", true, |s, cx| {
                s.separate(cx)
            }))
        }
        let tempo = |id: &'static str, t: &'static str, delta: f64| {
            button(cx, id, t, false, move |s, _| s.adjust_tempo(1., delta))
        };
        r.child(
            row()
                .gap_1()
                .child(button(cx, "half", "÷2", false, |s, _| {
                    s.adjust_tempo(0.5, 0.)
                }))
                .child(tempo("slower", "−1", -1.))
                .child(tempo("fine-minus", "−0,01", -0.01))
                .child(
                    button(cx, "edit-bpm", format!("{:.2} BPM", m.bpm), true, |s, _| {
                        s.dialog = Some(Dialog::Tempo(TempoInput::new(s.song().unwrap().mix.bpm)));
                    })
                    .min_w(px(84.))
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(tempo("fine-plus", "+0,01", 0.01))
                .child(tempo("faster", "+1", 1.))
                .child(button(cx, "double", "×2", false, |s, _| {
                    s.adjust_tempo(2., 0.)
                })),
        )
        .child(button(cx, "tap", "Tap", false, |s, _| s.tap()))
        .child(button(
            cx,
            "meter",
            format!("{}/4", m.meter),
            false,
            |s, _| {
                let meter = &mut s.lib.songs[s.lib.selected].mix.meter;
                *meter = 7 - *meter;
                s.changed()
            },
        ))
    }
    fn controls(&self, i: usize, cx: &Context<Self>) -> Div {
        let ch = self.song().unwrap().mix.channels[i];
        row()
            .gap_1()
            .child(
                button(cx, format!("mute{i}"), "M", ch.muted, move |s, _| {
                    let c = &mut s.lib.songs[s.lib.selected].mix.channels[i];
                    c.muted = !c.muted;
                    s.changed()
                })
                .w(px(24.))
                .h(px(23.))
                .when(ch.muted, |e| e.bg(rgb(0xb44537)).text_color(rgb(WHITE))),
            )
            .child(
                button(
                    cx,
                    format!("solo{i}"),
                    "S",
                    self.monitor.solo[i],
                    move |s, _| {
                        s.monitor.solo[i] = !s.monitor.solo[i];
                        s.monitor.original = false;
                        s.changed()
                    },
                )
                .w(px(24.))
                .h(px(23.))
                .when(self.monitor.solo[i], |e| {
                    e.bg(rgb(0xffcb63)).text_color(rgb(TEXT))
                }),
            )
    }
    fn route(&self, i: usize, cx: &Context<Self>) -> Div {
        let ch = self.song().unwrap().mix.channels[i];
        if i == CLICK {
            return col()
                .items_center()
                .gap_1()
                .child(small("Только PH"))
                .child(
                    button(
                        cx,
                        "click-on",
                        if ch.muted {
                            "Включить"
                        } else {
                            "Включён"
                        },
                        !ch.muted,
                        |s, _| {
                            let c = &mut s.lib.songs[s.lib.selected].mix.channels[CLICK];
                            c.muted = !c.muted;
                            s.changed()
                        },
                    )
                    .h(px(23.)),
                );
        }
        col()
            .items_center()
            .gap_1()
            .child(
                button(
                    cx,
                    format!("route{i}"),
                    OUTPUTS[ch.line as usize],
                    false,
                    move |s, _| {
                        let c = &mut s.lib.songs[s.lib.selected].mix.channels[i];
                        c.line = (c.line + 1) % 4;
                        s.changed()
                    },
                )
                .h(px(24.))
                .w(px(83.)),
            )
            .child(
                button(
                    cx,
                    format!("phones{i}"),
                    if ch.phones { "✓  PH" } else { "PH" },
                    ch.phones,
                    move |s, _| {
                        let c = &mut s.lib.songs[s.lib.selected].mix.channels[i];
                        c.phones = !c.phones;
                        s.changed()
                    },
                )
                .h(px(23.))
                .w(px(83.)),
            )
    }
    fn gain(&mut self, i: usize, p: f32) {
        let c = &mut self.lib.songs[self.lib.selected].mix.channels[i];
        c.db = ((p * 42.).round() as i8) - 36;
        self.changed()
    }
    fn fader(&self, i: usize, vert: bool, cx: &Context<Self>) -> Div {
        let db = self.song().unwrap().mix.channels[i].db;
        let value = (db as f32 + 36.) / 42.;
        let area = Rc::new(Cell::new(Bounds::default()));
        let (a, b) = (area.clone(), area.clone());
        div()
            .when(vert, |e| e.w(px(47.)).h_full())
            .when(!vert, |e| e.flex_1().h(px(22.)))
            .cursor_pointer()
            .child(
                canvas(
                    move |bounds, _, _| area.set(bounds),
                    move |bounds, _, w, _| {
                        let (width, h) =
                            (f32::from(bounds.size.width), f32::from(bounds.size.height));
                        if vert {
                            let x = width * 0.5;
                            let y = 7. + (h - 14.) * (1. - value);
                            box_at(w, bounds, x - 3., 6., 6., h - 12., LINE);
                            box_at(w, bounds, x - 2., y, 4., h - y - 5., COLORS[i]);
                            for j in 0..8 {
                                box_at(w, bounds, 0., 7. + (h - 14.) * j as f32 / 7., 7., 1., SUB)
                            }
                            box_at(w, bounds, x - 15., y - 6., 30., 13., TEXT);
                            box_at(w, bounds, x - 14., y, 28., 1., WHITE);
                        } else {
                            let x = 5. + (width - 10.) * value;
                            box_at(w, bounds, 0., h / 2. - 2., width, 4., LINE);
                            box_at(w, bounds, 0., h / 2. - 2., x, 4., COLORS[i]);
                            box_at(w, bounds, x - 4., h / 2. - 6., 8., 12., TEXT);
                        }
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.gain(i, percent(a.get(), e.position, vert));
                    cx.notify()
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if e.dragging() && s.timeline_drag.is_none() && s.dialog.is_none() {
                    s.gain(i, percent(b.get(), e.position, vert));
                    cx.notify()
                }
            }))
    }
    fn viewport(&self) -> (usize, usize) {
        let len = self.song().unwrap().frames;
        if self.mode != Mode::Tracks {
            return (0, len);
        }
        let span = ((len as f64 / self.zoom as f64).round() as usize).clamp(1, len);
        (self.view_start.min(len - span), span)
    }

    fn zoom_by(&mut self, factor: f32) {
        if self.timeline_drag.is_some() || self.mode != Mode::Tracks || self.dialog.is_some() {
            return;
        }
        let (start, span) = self.viewport();
        let anchor = if self.follow_position {
            self.frame
        } else {
            start + span / 2
        };
        self.zoom = (self.zoom * factor).clamp(1., 64.);
        let (_, new_span) = self.viewport();
        self.view_start = anchor
            .saturating_sub(new_span / 2)
            .min(self.song().unwrap().frames - new_span);
        if self.zoom == 1. {
            self.follow_position = true;
        }
    }

    fn pan(&mut self, start: usize, span: usize, dx: f32, width: Pixels) {
        let next = pan_start(start, span, self.song().unwrap().frames, dx, width.into());
        if next != self.view_start {
            self.view_start = next;
            self.follow_position = false;
        }
    }

    fn zoom_area(&self, area: Div, bounds: Rc<Cell<Bounds<Pixels>>>, cx: &Context<Self>) -> Div {
        area.on_scroll(cx.listener(move |s, e: &gpui::ScrollEvent, _, cx| {
            if s.timeline_drag.is_some() || s.dialog.is_some() {
                return;
            }
            let delta = e.delta.pixel_delta(px(32.));
            let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
            // Use one axis per event so a diagonal swipe does not zoom while panning.
            if dx.abs() > dy.abs() || e.modifiers.shift {
                let (start, span) = s.viewport();
                let shift = if dx.abs() > dy.abs() { dx } else { dy };
                s.pan(start, span, shift, bounds.get().size.width);
            } else if dy.abs() > 0.01 {
                s.zoom_by((dy * 0.006).clamp(-0.7, 0.7).exp());
            } else {
                return;
            }
            cx.stop_propagation();
            cx.notify();
        }))
        .on_pinch(cx.listener(|s, e: &gpui::PinchEvent, _, cx| {
            s.zoom_by((1. + e.delta).max(0.1));
            cx.stop_propagation();
            cx.notify();
        }))
    }

    fn begin_drag(&mut self, bounds: Bounds<Pixels>, pos: gpui::Point<Pixels>, ruler: bool) {
        if self.dialog.is_some() || self.timeline_drag.is_some() {
            return;
        }
        let (start, span) = self.viewport();
        let on_handle = TimelineDrag::on_handle(bounds, pos, self.frame, start, span);
        let kind = if ruler && !on_handle && span < self.song().unwrap().frames {
            DragKind::Pan {
                origin: pos.x,
                moved: false,
            }
        } else {
            let resume = self.player.is_some();
            self.pause();
            DragKind::Seek { resume }
        };
        self.timeline_drag = Some(TimelineDrag {
            bounds,
            start,
            span,
            kind,
        });
        self.drag_to(pos);
    }

    fn drag_to(&mut self, pos: gpui::Point<Pixels>) {
        let Some(drag) = &mut self.timeline_drag else {
            return;
        };
        if let Some(dx) = drag.pan_delta(pos.x) {
            let (start, span, width) = (drag.start, drag.span, drag.bounds.size.width);
            self.pan(start, span, dx, width);
        } else if matches!(drag.kind, DragKind::Seek { .. }) {
            let frame = drag.frame_at(pos.x);
            self.seek(frame);
        }
    }

    fn release_drag(&mut self) {
        let Some(drag) = self.timeline_drag.take() else {
            return;
        };
        if let Some(frame) = drag.click_frame() {
            self.seek(frame);
        } else if matches!(drag.kind, DragKind::Seek { resume: true }) {
            self.play();
        }
    }

    fn ruler(&self, cx: &Context<Self>) -> Div {
        let (start, span) = self.viewport();
        let area = Rc::new(Cell::new(Bounds::default()));
        let target = area.clone();
        let frame = self.frame;
        let scroll_bounds = area.clone();
        let active = matches!(
            self.timeline_drag,
            Some(TimelineDrag {
                kind: DragKind::Seek { .. },
                ..
            })
        );
        let panning = matches!(
            self.timeline_drag,
            Some(TimelineDrag {
                kind: DragKind::Pan { .. },
                ..
            })
        );
        let track = col()
            .flex_1()
            .h_full()
            .cursor(if panning {
                gpui::CursorStyle::ClosedHand
            } else if self.zoom > 1. && !active {
                gpui::CursorStyle::OpenHand
            } else {
                gpui::CursorStyle::ResizeLeftRight
            })
            .child(row().justify_between().px_1().children((0..=5).map(|p| {
                let frame = start + span * p / 5;
                let label = if span < 10 * RATE {
                    format!("{}.{:02}", clock(frame / RATE), frame * 100 / RATE % 100)
                } else {
                    clock(frame / RATE)
                };
                small(label).text_size(px(11.))
            })))
            .child(
                canvas(
                    move |b, _, _| area.set(b),
                    move |b, _, w, _| {
                        let width = f32::from(b.size.width);
                        box_at(w, b, 0., 0., width, 1., LINE);
                        let Some((x, mid)) = handle_center(frame, start, span, width) else {
                            return;
                        };
                        let color = if active { 0xa14304 } else { 0xd66a16 };
                        box_at(w, b, mid - 9., 0., 18., 9., color);
                        for i in [-4., 0., 4.] {
                            box_at(w, b, mid + i, 2., 1., 5., WHITE);
                        }
                        for y in 0..5 {
                            let r = 5. - y as f32;
                            let tip = mid + (x - mid) * (y as f32 / 4.);
                            box_at(w, b, tip - r, 9. + y as f32, 2. * r, 1., color);
                        }
                    },
                )
                .w_full()
                .h(px(14.)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.begin_drag(target.get(), e.position, true);
                    cx.notify()
                }),
            );
        self.zoom_area(track, scroll_bounds, cx)
    }
    fn wave(&self, i: usize, cx: &Context<Self>) -> Div {
        let s = self.song().unwrap();
        let peaks = self.audio.as_ref().unwrap().peaks[i].clone();
        let (start, span) = self.viewport();
        let frame = self.frame;
        let m = s.mix;
        let is_overview = self.mode != Mode::Tracks;
        let muted = !is_overview
            && (m.channels[i].muted || self.monitor.solo.contains(&true) && !self.monitor.solo[i]);
        let area = Rc::new(Cell::new(Bounds::default()));
        let a = area.clone();
        let scroll_bounds = area.clone();
        let wave = div()
            .h_full()
            .flex_1()
            .overflow_hidden()
            .bg(rgba((COLORS[i] << 8) | 11))
            .cursor_crosshair()
            .child(
                canvas(
                    move |bounds, _, _| area.set(bounds),
                    move |bounds, _, win, _| {
                        let width = f32::from(bounds.size.width);
                        let h = f32::from(bounds.size.height);
                        let mid = h / 2.;
                        let pos =
                            frame.saturating_sub(start).min(span) as f32 / span as f32 * width;
                        let x_of =
                            |n: f64| ((n - start as f64) * width as f64 / span as f64) as f32;
                        win.paint_quad(fill(
                            Bounds::new(bounds.origin, size(px(pos), bounds.size.height)),
                            rgba((COLORS[i] << 8) | 17),
                        ));
                        box_at(win, bounds, 0., mid, width, 1., LINE);
                        let period = RATE as f64 * 60. / m.bpm;
                        let first = start.saturating_sub(m.first) as f64 / period;
                        let beat_width = width * period as f32 / span as f32;
                        let group = if beat_width > 12. {
                            1
                        } else if beat_width > 2. {
                            m.meter as usize
                        } else {
                            m.meter as usize * 4
                        };
                        for k in first.floor() as usize.. {
                            let x = x_of(m.first as f64 + k as f64 * period);
                            if x >= width {
                                break;
                            }
                            if x < 0. {
                                continue;
                            }
                            if k % group == 0 {
                                box_at(win, bounds, x, 0., 1., h, LINE)
                            }
                            if i == CLICK && (beat_width > 2. || k % m.meter as usize == 0) {
                                let extent = mid
                                    * if k % m.meter as usize == 0 {
                                        0.72
                                    } else {
                                        0.37
                                    };
                                box_at(
                                    win,
                                    bounds,
                                    x,
                                    mid - extent,
                                    1.5,
                                    extent * 2.,
                                    if muted { 0xc3b9a2 } else { COLORS[i] },
                                )
                            }
                        }
                        if i != CLICK {
                            let count = width.max(1.) as usize;
                            for k in 0..count {
                                let lo = (start + k * span / count) / 256;
                                let hi =
                                    ((start + (k + 1) * span / count) / 256 + 1).min(peaks.len());
                                let peak = peaks[lo..hi].iter().copied().fold(0., f32::max);
                                let extent = mid * 0.88 * peak.sqrt().min(1.);
                                box_at(
                                    win,
                                    bounds,
                                    k as f32,
                                    mid - extent,
                                    1.,
                                    (extent * 2.).max(1.),
                                    if muted { 0xbcc4cc } else { COLORS[i] },
                                )
                            }
                        }
                        if (start..=start + span).contains(&frame) {
                            box_at(
                                win,
                                bounds,
                                pos.min((width - 2.).max(0.)),
                                0.,
                                2.,
                                h,
                                0xd66a16,
                            );
                        }
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.begin_drag(a.get(), e.position, false);
                    cx.notify()
                }),
            );
        if is_overview {
            wave
        } else {
            self.zoom_area(wave, scroll_bounds, cx)
        }
    }
    fn tracks(&self, cx: &Context<Self>) -> Div {
        let song = self.song().unwrap();
        let mut editor = col().flex_1().h_full().child(self.title(cx)).child(
            row()
                .h(px(32.))
                .gap_0()
                .flex_shrink_0()
                .border_b_1()
                .border_color(rgb(LINE))
                .bg(rgb(PANEL))
                .child(
                    div()
                        .pl_3()
                        .w(px(173.))
                        .when(self.follow_position, |d| d.child(label("ДОРОЖКИ")))
                        .when(!self.follow_position, |d| {
                            d.child(
                                button(cx, "follow-playhead", "К позиции", true, |s, _| {
                                    s.follow_position = true;
                                    s.zoom_by(1.);
                                })
                                .h(px(23.)),
                            )
                        }),
                )
                .child(self.ruler(cx))
                .child(label("ВЫХОДЫ").w(px(103.)).text_center()),
        );
        for &i in song.lanes() {
            let db = song.mix.channels[i].db;
            let settings = col()
                .w(px(173.))
                .flex_shrink_0()
                .px_3()
                .gap_2()
                .child(
                    row()
                        .justify_between()
                        .child(channel_name(i))
                        .child(self.controls(i, cx)),
                )
                .child(
                    row()
                        .child(self.fader(i, false, cx))
                        .child(small(format!("{db} dB")).w(px(41.)).text_right()),
                );
            editor = editor.child(
                row()
                    .gap_0()
                    .flex_1()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(settings)
                    .child(self.wave(i, cx))
                    .child(div().w(px(103.)).child(self.route(i, cx))),
            )
        }
        editor.child(
            row()
                .px_3()
                .h(px(41.))
                .flex_shrink_0()
                .child(button(
                    cx,
                    "downbeat",
                    "Задать первую долю",
                    false,
                    |s, _| {
                        let song = &mut s.lib.songs[s.lib.selected];
                        song.mix.first = s.frame.min(song.frames - 1);
                        s.changed()
                    },
                ))
                .child(small(format!(
                    "{}.{:03}",
                    clock(song.mix.first / RATE),
                    song.mix.first * 1000 / RATE % 1000
                )))
                .child(button(cx, "resetbeat", "Сброс", false, |s, _| {
                    s.lib.songs[s.lib.selected].mix.first = 0;
                    s.changed()
                }))
                .child(space())
                .child(button(cx, "zoomout", "−", false, |s, _| s.zoom_by(0.5)))
                .child(small(format!("{:.1}×", self.zoom)))
                .child(button(cx, "zoomin", "＋", false, |s, _| s.zoom_by(2.))),
        )
    }
    fn meter(&self, i: usize) -> Div {
        let level = self.levels[i];
        div().h_full().w(px(13.)).child(
            canvas(
                |_, _, _| {},
                move |b, _, w, _| {
                    let h = f32::from(b.size.height);
                    let value = ((level.log10() * 20. + 48.) / 48.).clamp(0., 1.);
                    for k in 0..(h / 5.) as usize {
                        let fraction = (k + 1) as f32 * 5. / h;
                        let color = if fraction > value {
                            0xdde1e6
                        } else if fraction > 0.97 {
                            0xdb5a46
                        } else if fraction > 0.83 {
                            0xda9932
                        } else {
                            0x27987a
                        };
                        box_at(w, b, 0., h - 5. * (k + 1) as f32, 13., 4., color)
                    }
                },
            )
            .size_full(),
        )
    }
    fn mixer(&self, cx: &Context<Self>) -> Div {
        let song = self.song().unwrap();
        let mut channels = row().flex_1().gap_0();
        for &i in song.lanes() {
            channels = channels.child(
                col()
                    .flex_1()
                    .h_full()
                    .items_center()
                    .py_3()
                    .gap_2()
                    .border_r_1()
                    .border_color(rgb(LINE))
                    .child(channel_name(i))
                    .child(self.controls(i, cx))
                    .child(
                        row()
                            .flex_1()
                            .child(
                                col().h_full().justify_between().children(
                                    ["+6", "0", "−6", "−12", "−18", "−24", "−30", "−36"]
                                        .map(|v| small(v).text_size(px(10.))),
                                ),
                            )
                            .child(self.fader(i, true, cx))
                            .child(self.meter(i)),
                    )
                    .child(small(format!("{} dB", song.mix.channels[i].db)))
                    .child(self.route(i, cx)),
            )
        }
        channels = channels.child(
            col()
                .flex_1()
                .items_center()
                .bg(rgb(PANEL))
                .h_full()
                .gap_3()
                .py_3()
                .child("Выход")
                .child(small(MONITORS[self.monitor.bus]))
                .child(self.meter(6).flex_1().h_auto())
                .child(small(if self.levels[6] == 0. {
                    "−∞ dB".into()
                } else {
                    format!("{:.1} dB", self.levels[6].log10() * 20.)
                }))
                .child(button(cx, "mon-mix", "Сменить", false, |s, _| {
                    s.next_monitor()
                })),
        );
        col()
            .flex_1()
            .h_full()
            .child(self.title(cx))
            .child(
                row()
                    .h(px(89.))
                    .flex_shrink_0()
                    .child(self.wave(SOURCE, cx)),
            )
            .child(channels)
    }
    fn next_monitor(&mut self) {
        self.monitor.bus = (self.monitor.bus + 1) % 5;
        self.monitor.original = false;
        self.changed()
    }
    fn setlist(&self, cx: &Context<Self>) -> Div {
        let Some(list) = self.lib.playlist() else {
            return col()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .gap_3()
                .child("Плейлистов пока нет")
                .child(primary(button(
                    cx,
                    "first-playlist",
                    "+ Создать плейлист",
                    false,
                    |s, _| s.new_playlist(None),
                )));
        };
        let active = self.lib.active;
        let song = self.song().unwrap();
        let length: usize = list.order.iter().map(|&i| self.lib.songs[i].frames).sum();
        let mut queue = col()
            .id(("queue", active))
            .debug_selector(|| "queue".to_owned())
            .track_scroll(&self.queue_scroll)
            .on_drop(cx.listener(|s, track: &drag::LibraryTrack, win, cx| {
                s.drop_library_track(track.0, win.mouse_position().y);
                cx.notify();
            }))
            .on_drop(cx.listener(|s, entry: &drag::SetEntry, win, cx| {
                s.drop_entry(entry.0, win.mouse_position().y);
                cx.notify();
            }))
            .overflow_y_scroll()
            .min_h_0()
            .flex_1();
        if list.order.is_empty() {
            queue = queue.child(
                small("Перетащите сюда песню из библиотеки или добавьте её кнопкой внизу.").p_4(),
            )
        }
        for (pos, &i) in list.order.iter().enumerate() {
            let t = &self.lib.songs[i];
            let selected = self.set_pos == Some(pos);
            queue = queue.child(
                row()
                    .h(px(51.))
                    .flex_shrink_0()
                    .px_2()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .when(selected, |e| e.bg(rgb(SOFT)))
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .id(("queueitem", pos))
                            .debug_selector(|| format!("entry-{pos}"))
                            .cursor_pointer()
                            .map(|r| self.draggable(r, drag::SetEntry(pos), &t.title, false))
                            .child(col().gap(px(2.)).children((0..3).map(|_| {
                                row().gap(px(2.)).children(
                                    (0..2).map(|_| div().size(px(2.5)).rounded_full().bg(rgb(SUB))),
                                )
                            })))
                            .child(small(format!("{:02}", pos + 1)))
                            .child(div().flex_1().truncate().child(t.title.clone()))
                            .child(small(clock(t.seconds())))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.load(i, Some(pos), cx);
                                cx.notify()
                            })),
                    )
                    .child(button(
                        cx,
                        format!("raise{pos}"),
                        "↑",
                        false,
                        move |s, _| {
                            if pos > 0 {
                                s.move_entry(pos, pos - 1);
                            }
                        },
                    ))
                    .child(button(cx, format!("del{pos}"), "×", false, move |s, _| {
                        s.lib.playlists[active].order.remove(pos);
                        s.set_pos = s
                            .set_pos
                            .filter(|&k| k != pos)
                            .map(|k| if k > pos { k - 1 } else { k });
                        s.changed()
                    })),
            )
        }
        let left = col()
            .w(px(318.))
            .h_full()
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .px_3()
                    .h(px(69.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        col()
                            .flex_1()
                            .child(div().truncate().child(list.title.clone()))
                            .child(small(format!(
                                "{} тр. · {}",
                                list.order.len(),
                                clock(length / RATE)
                            ))),
                    )
                    .child(button(cx, "auto", "AUTO", list.auto, move |s, _| {
                        let list = &mut s.lib.playlists[active];
                        list.auto = !list.auto;
                        s.changed()
                    })),
            )
            .child(queue)
            .child(
                div().p_3().child(
                    button(
                        cx,
                        "addset",
                        "+  Добавить выбранную песню",
                        false,
                        move |s, _| s.add_to_set(s.lib.selected, active, true),
                    )
                    .w_full(),
                ),
            );
        let mut matrix = col().flex_1().p_3().gap_1().child(
            row()
                .child(label("ВЫХОДЫ").flex_1())
                .children(["1/2", "3/4", "5/6", "PH"].map(|t| label(t).w(px(52.)).text_center())),
        );
        for &i in song.lanes() {
            let ch = song.mix.channels[i];
            let mut r = row()
                .flex_1()
                .border_t_1()
                .border_color(rgb(LINE))
                .child(channel_name(i).flex_1());
            for bus in 1..=4 {
                let active = !ch.muted && if bus == 4 { ch.phones } else { ch.line == bus };
                if i == CLICK && bus != 4 {
                    r = r.child(div().w(px(52.)));
                    continue;
                }
                r = r.child(
                    button(
                        cx,
                        format!("matrix{i}-{bus}"),
                        if active { "✓" } else { "–" },
                        active,
                        move |s, _| {
                            let ch = &mut s.lib.songs[s.lib.selected].mix.channels[i];
                            if i == CLICK {
                                ch.muted = !ch.muted
                            } else if bus == 4 {
                                ch.phones = !ch.phones || ch.muted;
                                ch.muted = false
                            } else {
                                ch.line = if ch.line == bus && !ch.muted { 0 } else { bus };
                                ch.muted = false
                            }
                            s.changed()
                        },
                    )
                    .w(px(52.)),
                )
            }
            matrix = matrix.child(r)
        }
        col().h_full().flex_1().child(self.title(cx)).child(
            row().gap_0().min_h_0().flex_1().child(left).child(
                col()
                    .h_full()
                    .flex_1()
                    .child(
                        row()
                            .h(px(78.))
                            .flex_shrink_0()
                            .child(self.wave(SOURCE, cx)),
                    )
                    .child(matrix),
            ),
        )
    }
    fn transport(&self, cx: &Context<Self>) -> Div {
        let len = self.song().map_or(0, Song::seconds);
        row()
            .h(px(63.))
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .px_4()
            .border_t_1()
            .border_color(rgb(LINE))
            .child(jump_button(cx, false))
            .child(
                primary(button(
                    cx,
                    "play",
                    if self.player.is_none() { "▶" } else { "Ⅱ" },
                    false,
                    |s, _| s.play(),
                ))
                .rounded_full()
                .size(px(38.))
                .text_size(px(16.)),
            )
            .child(button(cx, "stop", "■", false, |s, _| {
                s.pause();
                s.frame = 0;
                s.follow_position = true;
                s.view_start = 0;
            }))
            .child(jump_button(cx, true))
            .child(
                div()
                    .ml_2()
                    .text_size(px(19.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(clock(self.frame / RATE)),
            )
            .child(small(format!("/ {}", clock(len))))
            .child(space())
            .child(button(
                cx,
                "source",
                "Оригинал",
                self.monitor.original,
                |s, _| {
                    s.monitor.original = true;
                    s.changed()
                },
            ))
            .child(button(
                cx,
                "processed",
                "Микс",
                !self.monitor.original,
                |s, _| {
                    s.monitor.original = false;
                    s.changed()
                },
            ))
            .child(
                button(
                    cx,
                    "monitor",
                    format!("{}   ›", MONITORS[self.monitor.bus]),
                    false,
                    |s, _| s.next_monitor(),
                )
                .min_w(px(127.)),
            )
    }
    fn empty(&self, cx: &Context<Self>) -> Div {
        col()
            .flex_1()
            .h_full()
            .justify_center()
            .items_center()
            .gap_3()
            .child(
                row().gap(px(4.)).children(
                    [12., 23., 39., 26., 50., 33., 19., 30., 17., 9.]
                        .into_iter()
                        .map(|v| div().w(px(5.)).rounded_md().h(px(v)).bg(rgb(HOT))),
                ),
            )
            .child(
                div()
                    .text_size(px(22.))
                    .font_weight(FontWeight::BOLD)
                    .child("Добавьте первую песню"),
            )
            .child(small(
                "WAV или MP3  ·  44,1 / 48 кГц  ·  локальная обработка",
            ))
            .child(primary(button(
                cx,
                "first-import",
                "Выбрать файл…",
                false,
                |s, cx| s.prompt(FileAction::Import, cx),
            )))
    }
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drag_pointer = cx.has_active_drag().then(|| window.mouse_position());
        if self.follow_position
            && self.mode == Mode::Tracks
            && self.audio.is_some()
            && self.timeline_drag.is_none()
        {
            let (start, span) = self.viewport();
            if self.frame < start || self.frame >= start + span {
                self.view_start = self
                    .frame
                    .saturating_sub(span / 5)
                    .min(self.song().unwrap().frames - span);
            }
        }
        let mut center = row().flex_1().min_h_0().gap_0();
        if self.mode != Mode::Mixer || self.audio.is_none() {
            center = center.child(self.sidebar(cx))
        }
        center = if self.audio.is_none()
            && matches!(self.dialog, Some(Dialog::Busy(FileAction::Load(_), ..)))
        {
            center.child(space())
        } else if self.audio.is_none() {
            center.child(self.empty(cx))
        } else {
            match self.mode {
                Mode::Tracks => center.child(self.tracks(cx)),
                Mode::Mixer => center.child(self.mixer(cx)),
                Mode::Set => center.child(self.setlist(cx)),
            }
        };
        let msg = if let Some(job) = &self.job {
            format!(
                "Разделение на 4 партии · {}%",
                job.percent.load(Ordering::Relaxed)
            )
        } else if !self.message.is_empty() {
            self.message.clone()
        } else if self.dirty.is_some() {
            "Сохранение…".into()
        } else {
            "Локальная библиотека    ·    Пробел — воспроизведение    ·    1 / 2 / 3 — режимы"
                .into()
        };
        col()
            .size_full()
            .bg(rgb(BACK))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_action(|_: &AboutStudio, window, cx| {
                let _ = window.prompt(
                    gpui::PromptLevel::Info,
                    "BTrack Studio",
                    Some(concat!(
                        "Версия ",
                        env!("CARGO_PKG_VERSION"),
                        "\nЗагрузка по USB · BT17C/1 и BT17B/1"
                    )),
                    &[gpui::PromptButton::ok("Готово")],
                    cx,
                );
            })
            .on_action(|_: &ToggleFullscreen, window, _| window.toggle_fullscreen())
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                if s.timeline_drag.is_some() {
                    if e.dragging() {
                        s.drag_to(e.position)
                    } else {
                        s.release_drag()
                    }
                    cx.notify()
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, e: &gpui::MouseUpEvent, _, cx| {
                    if s.timeline_drag.is_some() {
                        s.drag_to(e.position);
                        s.release_drag();
                        cx.notify()
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.release_drag();
                    cx.notify()
                }),
            )
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, win, cx| {
                if cx.has_active_drag() {
                    if e.keystroke.key == "escape" {
                        cx.stop_active_drag(win);
                    }
                    return;
                }
                if s.dialog.is_some() {
                    s.dialog_key(e, cx);
                    cx.notify();
                    return;
                }
                if s.timeline_drag.is_some() {
                    return;
                }
                match e.keystroke.key.as_str() {
                    "space" => s.play(),
                    "1" => s.mode(Mode::Tracks),
                    "2" => s.mode(Mode::Mixer),
                    "3" => s.mode(Mode::Set),
                    "left" => s.seek(s.frame.saturating_sub(5 * RATE)),
                    "right" => s.seek(s.frame + 5 * RATE),
                    "escape" if win.is_fullscreen() => win.toggle_fullscreen(),
                    "o" if e.keystroke.modifiers.platform => s.prompt(FileAction::Import, cx),
                    "q" if e.keystroke.modifiers.platform => cx.quit(),
                    _ => return,
                }
                cx.notify()
            }))
            .child(self.header(window.viewport_size().width < px(1080.), cx))
            .child(center)
            .child(self.transport(cx))
            .child(
                row()
                    .px_4()
                    .h(px(26.))
                    .flex_shrink_0()
                    .bg(rgb(WHITE))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(
                        small(msg)
                            .truncate()
                            .when(self.error, |e| e.text_color(rgb(0xb44537))),
                    ),
            )
            .when(self.dialog.is_some(), |e| e.child(self.modal(cx)))
    }
}

#[test]
fn ruler_distinguishes_handle_click_and_pan() {
    let bounds = Bounds::new(point(px(300.), px(100.)), size(px(200.), px(14.)));
    let hit = |x, y| TimelineDrag::on_handle(bounds, point(px(x), px(y)), 300, 200, 400);
    assert!(hit(350., 105.));
    assert!(!hit(350., 88.));
    assert!(!hit(410., 105.));
    let mut drag = TimelineDrag {
        bounds,
        start: 200,
        span: 400,
        kind: DragKind::Pan {
            origin: px(410.),
            moved: false,
        },
    };
    assert_eq!(drag.pan_delta(px(411.)), None);
    assert_eq!(drag.click_frame(), Some(420));
    assert_eq!(drag.pan_delta(px(390.)), Some(-20.));
    assert_eq!(drag.click_frame(), None);
    assert_eq!(drag.pan_delta(px(410.)), Some(0.));
    assert_eq!(drag.click_frame(), None);
}

#[test]
fn timeline_pan_is_bounded_and_reversible() {
    assert_eq!(pan_start(200, 400, 1000, -50., 200.), 300);
    assert_eq!(pan_start(300, 400, 1000, 50., 200.), 200);
    assert_eq!(pan_start(300, 400, 1000, 900., 200.), 0);
    assert_eq!(pan_start(300, 400, 1000, -900., 200.), 600);
    assert_eq!(pan_start(0, 1000, 1000, -50., 200.), 0);
}

#[test]
fn playhead_is_hidden_outside_the_visible_range() {
    assert_eq!(handle_center(49, 50, 100, 200.), None);
    assert_eq!(handle_center(151, 50, 100, 200.), None);
    assert_eq!(handle_center(100, 50, 100, 200.), Some((100., 100.)));
}

fn progress_bar(pct: Option<usize>, elapsed: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, w, _| {
            let width = f32::from(b.size.width);
            box_at(w, b, 0., 0., width, 6., LINE);
            let (x, len) = match pct {
                Some(n) => (0., width * n as f32 / 100.),
                None => (width * 0.38 * (1. - (elapsed * 4.).cos()), width * 0.24),
            };
            box_at(w, b, x, 0., len, 6., HOT);
        },
    )
    .h(px(6.))
    .w_full()
}
