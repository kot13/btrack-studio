use super::*;
use gpui::{Point, ScrollHandle};

pub(super) struct LibraryTrack(pub usize);
pub(super) struct SetEntry(pub usize);

struct Preview {
    title: String,
    offset: Point<Pixels>,
    queue: Option<(ScrollHandle, usize)>,
    full: bool,
}

// Compare with actual row centres so drawing and dropping use the same gap
// after scrolling, including the space below the final row.
fn insertion(scroll: &ScrollHandle, len: usize, y: Pixels) -> (usize, Pixels) {
    let offset = scroll.offset().y;
    let mut line = scroll.bounds().top();
    for i in 0..len {
        let Some(row) = scroll.bounds_for_item(i) else {
            break;
        };
        if y < row.center().y + offset {
            return (i, row.top() + offset);
        }
        line = row.bottom() + offset;
    }
    (len, line)
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let queue = self.queue.clone();
        let full = self.full;
        div()
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, win, _| {
                        let Some((scroll, len)) = queue else { return };
                        let b = scroll.bounds();
                        let pointer = win.mouse_position();
                        if b.contains(&pointer) {
                            let (_, y) = insertion(&scroll, len, pointer.y);
                            let top = (y - b.top() - px(1.))
                                .clamp(px(0.), (b.size.height - px(3.)).max(px(0.)));
                            box_at(
                                win,
                                b,
                                0.,
                                top.into(),
                                b.size.width.into(),
                                3.,
                                if full { 0xb44537 } else { HOT },
                            );
                        }
                    },
                )
                .absolute(),
            )
            .child(
                row()
                    .relative()
                    .left(self.offset.x + px(12.))
                    .top(self.offset.y + px(14.))
                    .debug_selector(|| "drag-preview".to_owned())
                    .w(px(182.))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .shadow_md()
                    .bg(rgb(HOT))
                    .text_color(rgb(WHITE))
                    .text_size(px(12.))
                    .child(div().flex_1().truncate().child(self.title.clone())),
            )
    }
}

impl Studio {
    pub(super) fn draggable<T: 'static>(
        &self,
        row: Stateful<Div>,
        payload: T,
        title: &str,
        adding: bool,
    ) -> Stateful<Div> {
        if self.working || self.read_only {
            return row;
        }
        let title = title.to_owned();
        let len = self.lib.order().len();
        let queue =
            (self.mode == Mode::Set && self.audio.is_some() && self.lib.playlist().is_some())
                .then(|| (self.queue_scroll.clone(), len));
        row.cursor_grab().on_drag(payload, move |_, offset, _, cx| {
            cx.new(|_| Preview {
                title: title.clone(),
                offset,
                queue: queue.clone(),
                full: adding && len >= 128,
            })
        })
    }

    pub(super) fn drop_library_track(&mut self, song: usize, y: Pixels) {
        let list = self.lib.active;
        let (gap, _) = insertion(&self.queue_scroll, self.lib.order().len(), y);
        if self
            .edit_library(|lib| lib.insert_into_set(song, list, Some(gap)))
            .is_some()
        {
            self.set_pos = self.set_pos.map(|k| if k >= gap { k + 1 } else { k });
            self.added_message(song, list, gap + 1);
        }
    }

    pub(super) fn drop_entry(&mut self, from: usize, y: Pixels) {
        let (gap, _) = insertion(&self.queue_scroll, self.lib.order().len(), y);
        self.move_entry(from, gap);
    }

    pub(super) fn move_entry(&mut self, from: usize, gap: usize) {
        if gap == from || gap == from + 1 {
            return;
        }
        let playing = self.set_pos;
        if let Some(position) =
            self.edit_library(|lib| lib.playlists[lib.active].move_entry(from, gap, playing))
        {
            self.set_pos = position;
        }
    }

    pub(crate) fn scroll_during_drag(&mut self, cx: &mut Context<Self>) {
        if !cx.has_active_drag() {
            self.drag_pointer = None;
            return;
        }
        let Some(pointer) = self.drag_pointer else {
            return;
        };
        if edge_scroll(&self.playlist_scroll, pointer)
            || (self.mode == Mode::Set && edge_scroll(&self.queue_scroll, pointer))
        {
            cx.notify();
        }
    }
}

fn edge_scroll(scroll: &ScrollHandle, pointer: Point<Pixels>) -> bool {
    let bounds = scroll.bounds();
    if !bounds.contains(&pointer) {
        return false;
    }
    let mut offset = scroll.offset();
    let top = f32::from(pointer.y - bounds.top());
    let bottom = f32::from(bounds.bottom() - pointer.y);
    let delta = (24. - top).max(0.) - (24. - bottom).max(0.);
    let y = (offset.y + px(delta)).clamp(-scroll.max_offset().y, px(0.));
    if y == offset.y {
        return false;
    }
    offset.y = y;
    scroll.set_offset(offset);
    true
}
