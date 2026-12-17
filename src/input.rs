// 仿 NekoDrop 的单行输入框控件（GPUI），摘自 NekoDrop (GPL-2.0) nekodrop-gpui/src/input.rs 并适配
use gpui::{prelude::*, *};
use std::ops::Range;

const BG: u32 = 0xffffff;
const INK: u32 = 0x1b1b1f;
const TEAL: u32 = 0x0f766e;
const TINT: u32 = 0xe3eeee;

#[derive(Default, Clone)]
pub struct Edit {
    pub text: String,
    pub secret: bool,
    pub limit: Option<usize>,
    pub focus: Option<FocusHandle>,
    selection: Range<usize>,
    marked: Option<Range<usize>>,
}
impl Edit {
    pub fn init(&mut self, cx: &App, value: String) {
        let end = value.encode_utf16().count();
        *self = Self {
            text: value,
            secret: false,
            limit: None,
            focus: Some(cx.focus_handle()),
            selection: end..end,
            marked: None,
        };
    }
    fn bytes(&self, range: Range<usize>) -> Range<usize> {
        let pos = |target| {
            let mut u = 0;
            for (i, c) in self.text.char_indices() {
                if u >= target {
                    return i;
                }
                u += c.len_utf16()
            }
            self.text.len()
        };
        let start = pos(range.start);
        start..pos(range.end).max(start)
    }
    fn clipboard_selection(&mut self, cut: bool) -> Option<String> {
        if self.secret || self.selection.is_empty() || self.marked.is_some() {
            return None;
        }
        let bytes = self.bytes(self.selection.clone());
        if bytes.is_empty() {
            return None;
        }
        let text = self.text[bytes].to_owned();
        if cut {
            self.replace(None, "");
        }
        Some(text)
    }
    fn mark_text(&mut self, r: Option<Range<usize>>, v: &str, selection: Option<Range<usize>>) {
        let mark = self.replace(r, v);
        if let Some(sel) = selection {
            let offset = |n| mark.start.saturating_add(n).min(mark.end);
            let span = self.bytes(offset(sel.start)..offset(sel.end));
            let units = |i| self.text[..i].encode_utf16().count();
            self.selection = units(span.start)..units(span.end);
        }
        self.marked = (!mark.is_empty()).then_some(mark);
    }
    fn replace(&mut self, range: Option<Range<usize>>, value: &str) -> Range<usize> {
        let r = range
            .or(self.marked.take())
            .unwrap_or(self.selection.clone());
        let b = self.bytes(r);
        let first = self.text[..b.start].encode_utf16().count();
        let mut clean = value.replace(['\n', '\r'], "");
        if let Some(limit) = self.limit {
            let retained = self.text.chars().count() - self.text[b.clone()].chars().count();
            clean = clean.chars().take(limit.saturating_sub(retained)).collect();
        }
        let end = first + clean.encode_utf16().count();
        self.text.replace_range(b, &clean);
        self.selection = end..end;
        first..end
    }
}

impl Edit {
    pub fn make(cx: &mut App, value: String, secret: bool) -> Entity<Edit> {
        cx.new(|cx| {
            let mut edit = Self::default();
            edit.init(cx, value);
            edit.secret = secret;
            edit
        })
    }
    pub fn reset(&mut self, value: String) {
        self.selection = 0..self.text.encode_utf16().count();
        self.marked = None;
        self.replace(None, &value);
    }
}
impl Render for Edit {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone().unwrap();
        let active = focus.is_focused(win);
        let input = cx.entity();
        let display = if self.secret {
            "●".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        };
        let f = focus.clone();
        let selection = self.bytes(self.selection.clone());
        let offset = |i| {
            if self.secret {
                self.text[..i].chars().count() * "●".len()
            } else {
                i
            }
        };
        let (left, right) = (offset(selection.start), offset(selection.end));
        div()
            .font_family("Microsoft YaHei UI")
            .id("entry")
            .size_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .px(px(12.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(if active { TEAL } else { 0xcecece }))
            .bg(rgb(BG))
            .track_focus(&focus)
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, w, cx| {
                    w.focus(&f, cx);
                    if !active {
                        s.selection = 0..s.text.encode_utf16().count()
                    }
                    cx.notify()
                }),
            )
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, _win, cx| {
                let edit = s;
                let key = e.keystroke.key.as_str();
                let end = edit.text.encode_utf16().count();
                let selected = edit.bytes(edit.selection.clone());
                match (e.keystroke.modifiers.control, key) {
                    (true, "a") => edit.selection = 0..end,
                    (true, "v") => {
                        if let Some(v) = cx.read_from_clipboard().and_then(|c| c.text()) {
                            edit.replace(None, &v);
                        }
                    }
                    (true, "c" | "x") => {
                        if let Some(value) = edit.clipboard_selection(key == "x") {
                            cx.write_to_clipboard(ClipboardItem::new_string(value));
                        }
                    }
                    (_, "backspace" | "delete") => {
                        if selected.is_empty() {
                            if key == "delete" {
                                edit.selection.end = (edit.selection.end + 1).min(end)
                            } else if let Some(c) = edit.text[..selected.start].chars().next_back() {
                                edit.selection.start -= c.len_utf16()
                            }
                        }
                        edit.replace(None, "");
                    }
                    (_, "left" | "right" | "home" | "end") => {
                        let p = match key {
                            "home" => 0,
                            "end" => end,
                            "left" => edit.selection.start.saturating_sub(
                                edit.text[..selected.start]
                                    .chars()
                                    .next_back()
                                    .map_or(0, char::len_utf16),
                            ),
                            _ => {
                                edit.selection.end
                                    + edit.text[selected.end..]
                                        .chars()
                                        .next()
                                        .map_or(0, char::len_utf16)
                            }
                        };
                        edit.selection = p..p;
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(INK))
                    .whitespace_nowrap()
                    .child(display[..left].to_owned()),
            )
            .when(left != right, |d| {
                d.child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(INK))
                        .whitespace_nowrap()
                        .when(active, |s| s.bg(rgb(TINT)))
                        .child(display[left..right].to_owned()),
                )
            })
            .when(active && left == right, |d| {
                d.child(div().flex_none().w(px(1.)).h(px(17.)).bg(rgb(INK)))
            })
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(INK))
                    .whitespace_nowrap()
                    .child(display[right..].to_owned()),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, win, cx| {
                        win.handle_input(&focus, ElementInputHandler::new(bounds, input), cx)
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}
impl EntityInputHandler for Edit {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let b = self.bytes(r);
        let v = &self.text;
        *actual = Some(v[..b.start].encode_utf16().count()..v[..b.end].encode_utf16().count());
        if self.secret {
            None
        } else {
            Some(v[b].to_owned())
        }
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.selection.clone(),
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone()
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        v: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(r, v);
        cx.notify()
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        v: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mark_text(r, v, selection);
        cx.notify()
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        b: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(b)
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.selection.end)
    }
}