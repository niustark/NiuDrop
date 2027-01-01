// SPDX-License-Identifier: Apache-2.0
//! 轻量文本输入控件：支持选区、常用快捷键、剪贴板与 IME 组合输入。
//! 默认单行；多行模式支持换行、按内容自适应高度，超过最大行数后滚动。

use gpui::{prelude::*, *};
use crate::theme::{rgb, input_bg};
use std::ops::Range;

const INK: u32 = 0x1b1b1f;
const EDGE_IDLE: u32 = 0xd7d7dc;
const EDGE_FOCUSED: u32 = 0x2c2c33;
const HIGHLIGHT: u32 = 0xe6e6ea;
const LINE_H: f32 = 20.0;
const FIELD_PAD_Y: f32 = 7.0;
const WRAP_W: f32 = 356.0;

#[derive(Default, Clone)]
pub struct Edit {
    pub text: String,
    pub limit: Option<usize>,
    pub focus: Option<FocusHandle>,
    /// 是否为多行输入（Enter 换行、高度自适应、超出后可滚动）。
    pub multiline: bool,
    /// 多行模式下最多显示的行数。
    pub max_lines: usize,
    /// 多行模式滚动到顶部的行号。
    scroll_top: usize,
    /// 选区另一端，单位为 UTF-16 code unit。
    tail: usize,
    /// 光标/选区活动端，单位为 UTF-16 code unit。
    head: usize,
    /// IME 正在组合的区间。
    preedit: Option<Range<usize>>,
}

impl Edit {
    pub fn make(cx: &mut App, initial: String) -> Entity<Self> {
        cx.new(|cx| {
            let mut field = Self {
                text: initial,
                max_lines: 1,
                focus: Some(cx.focus_handle()),
                ..Self::default()
            };
            let end = field.units_len();
            field.tail = end;
            field.head = end;
            field
        })
    }

    pub fn make_multiline(cx: &mut App, initial: String, max_lines: usize) -> Entity<Self> {
        cx.new(|cx| {
            let mut field = Self {
                text: initial,
                multiline: true,
                max_lines: max_lines.max(1),
                focus: Some(cx.focus_handle()),
                ..Self::default()
            };
            let end = field.units_len();
            field.tail = end;
            field.head = end;
            field
        })
    }

    pub fn reset(&mut self, value: String) {
        self.text = value;
        self.preedit = None;
        self.scroll_top = 0;
        let end = self.units_len();
        self.tail = end;
        self.head = end;
    }

    fn units_len(&self) -> usize {
        self.text.encode_utf16().count()
    }

    fn clamp_unit(&self, unit: usize) -> usize {
        unit.min(self.units_len())
    }

    fn normalized(&self) -> Range<usize> {
        let a = self.clamp_unit(self.tail);
        let b = self.clamp_unit(self.head);
        if a <= b {
            a..b
        } else {
            b..a
        }
    }

    fn byte_of(&self, unit: usize) -> usize {
        let target = self.clamp_unit(unit);
        let mut consumed = 0usize;
        for (byte, ch) in self.text.char_indices() {
            if consumed >= target {
                return byte;
            }
            let width = ch.len_utf16();
            if consumed + width > target {
                return byte;
            }
            consumed += width;
        }
        self.text.len()
    }

    fn unit_of_byte(&self, byte: usize) -> usize {
        let byte = byte.min(self.text.len());
        self.text[..byte].encode_utf16().count()
    }

    fn step_left(&self, unit: usize) -> usize {
        let byte = self.byte_of(unit);
        self.text[..byte]
            .chars()
            .next_back()
            .map_or(0, |ch| unit.saturating_sub(ch.len_utf16()))
    }

    fn step_right(&self, unit: usize) -> usize {
        let byte = self.byte_of(unit);
        match self.text.get(byte..).and_then(|s| s.chars().next()) {
            Some(ch) => self.clamp_unit(unit + ch.len_utf16()),
            None => self.units_len(),
        }
    }

    /// 多行模式下的视觉行区间（按显式换行与估算宽度折行）。
    fn layout_lines(&self) -> Vec<(usize, usize)> {
        let mut lines = Vec::new();
        let mut line_start = 0usize;
        let mut width = 0.0f32;
        for (idx, ch) in self.text.char_indices() {
            if ch == '\n' {
                lines.push((line_start, idx));
                line_start = idx + ch.len_utf8();
                width = 0.0;
                continue;
            }
            let w = if ch == ' ' {
                3.5
            } else if ch.is_ascii() {
                7.0
            } else {
                13.0
            };
            if width > 0.0 && width + w > WRAP_W {
                lines.push((line_start, idx));
                line_start = idx;
                width = w;
            } else {
                width += w;
            }
        }
        lines.push((line_start, self.text.len()));
        if lines.is_empty() {
            lines.push((0, 0));
        }
        lines
    }

    fn line_index_for_byte(lines: &[(usize, usize)], byte: usize) -> usize {
        // 同一位置可能同时是折行后的上一行行尾与下一行行首，优先取下一行。
        let mut chosen = 0usize;
        for (idx, (start, end)) in lines.iter().enumerate() {
            if byte >= *start && byte <= *end {
                chosen = idx;
            }
        }
        chosen
    }

    fn sync_scroll(&mut self) {
        if !self.multiline {
            return;
        }
        let lines = self.layout_lines();
        let max_lines = self.max_lines.max(1);
        let caret_line = Self::line_index_for_byte(&lines, self.byte_of(self.head));
        if caret_line < self.scroll_top {
            self.scroll_top = caret_line;
        } else if caret_line >= self.scroll_top + max_lines {
            self.scroll_top = caret_line + 1 - max_lines;
        }
        let max_top = lines.len().saturating_sub(max_lines);
        if self.scroll_top > max_top {
            self.scroll_top = max_top;
        }
    }

    fn sanitize(&self, incoming: &str, replacing: Range<usize>) -> String {
        let mut cleaned = String::new();
        let mut chars = incoming.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\r' {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                if self.multiline {
                    cleaned.push('\n');
                }
            } else if ch == '\n' {
                if self.multiline {
                    cleaned.push('\n');
                }
            } else {
                cleaned.push(ch);
            }
        }
        if let Some(max_chars) = self.limit {
            let keep_before = self.text[..self.byte_of(replacing.start)].chars().count();
            let keep_after = self.text[self.byte_of(replacing.end)..].chars().count();
            let allowance = max_chars.saturating_sub(keep_before + keep_after);
            if cleaned.chars().count() > allowance {
                cleaned = cleaned.chars().take(allowance).collect();
            }
        }
        cleaned
    }

    fn splice(&mut self, range: Range<usize>, incoming: &str) -> Range<usize> {
        let start = self.clamp_unit(range.start);
        let end = self.clamp_unit(range.end.max(start));
        let cleaned = self.sanitize(incoming, start..end);
        let from = self.byte_of(start);
        let to = self.byte_of(end);
        self.text.replace_range(from..to, &cleaned);
        let new_end = start + cleaned.encode_utf16().count();
        self.tail = new_end;
        self.head = new_end;
        self.sync_scroll();
        start..new_end
    }

    fn selected_text(&self) -> Option<String> {
        if self.preedit.is_some() {
            return None;
        }
        let range = self.normalized();
        if range.is_empty() {
            return None;
        }
        Some(self.text[self.byte_of(range.start)..self.byte_of(range.end)].to_owned())
    }

    /// Windows IME 的组合文本更新会传 `range = None`；此时必须替换上一次的组合区间，
    /// 否则每输一个拼音字母都会追加到旧组合文本后面，形成重复字母堆积。
    fn replacement_span(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .or_else(|| self.preedit.clone())
            .unwrap_or_else(|| self.normalized())
    }

    fn insert_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let range = self.normalized();
            self.splice(range, &value);
            self.preedit = None;
        }
    }

    fn copy_or_cut(&mut self, cut: bool, cx: &mut Context<Self>) {
        let Some(value) = self.selected_text() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        if cut {
            let range = self.normalized();
            self.splice(range, "");
            self.preedit = None;
        }
    }

    fn move_to(&mut self, position: usize, extend: bool) {
        let pos = self.clamp_unit(position);
        self.head = pos;
        if !extend {
            self.tail = pos;
        }
        self.sync_scroll();
    }

    fn move_home_line(&mut self, extend: bool) {
        let lines = self.layout_lines();
        let idx = Self::line_index_for_byte(&lines, self.byte_of(self.head));
        let byte = lines.get(idx).map(|(start, _)| *start).unwrap_or(0);
        self.move_to(self.unit_of_byte(byte), extend);
    }

    fn move_end_line(&mut self, extend: bool) {
        let lines = self.layout_lines();
        let idx = Self::line_index_for_byte(&lines, self.byte_of(self.head));
        let byte = lines.get(idx).map(|(_, end)| *end).unwrap_or(self.text.len());
        self.move_to(self.unit_of_byte(byte), extend);
    }

    fn move_vertical(&mut self, down: bool, extend: bool) {
        let lines = self.layout_lines();
        let byte = self.byte_of(self.head).min(self.text.len());
        let cur = Self::line_index_for_byte(&lines, byte);
        let target = if down {
            (cur + 1).min(lines.len().saturating_sub(1))
        } else {
            cur.saturating_sub(1)
        };
        if target == cur {
            return;
        }
        let (cur_start, cur_end) = lines[cur];
        let col_units = self.text[cur_start..byte.clamp(cur_start, cur_end)]
            .encode_utf16()
            .count();
        let (t_start, t_end) = lines[target];
        let mut units = 0usize;
        let mut target_byte = t_end;
        for (off, ch) in self.text[t_start..t_end].char_indices() {
            if units >= col_units {
                target_byte = t_start + off;
                break;
            }
            units += ch.len_utf16();
        }
        let unit = self.unit_of_byte(target_byte);
        self.move_to(unit, extend);
    }

    fn on_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let selection = self.normalized();

        if mods.control {
            match key {
                "a" => {
                    self.tail = 0;
                    self.head = self.units_len();
                    self.sync_scroll();
                    return true;
                }
                "c" => {
                    self.copy_or_cut(false, cx);
                    return true;
                }
                "x" => {
                    self.copy_or_cut(true, cx);
                    return true;
                }
                "v" => {
                    self.insert_clipboard(cx);
                    return true;
                }
                _ => {}
            }
        }

        match key {
            "enter" if self.multiline => {
                self.splice(selection, "\n");
                self.preedit = None;
            }
            "up" if self.multiline => self.move_vertical(false, mods.shift),
            "down" if self.multiline => self.move_vertical(true, mods.shift),
            "backspace" => {
                if selection.is_empty() {
                    let start = self.step_left(self.head);
                    self.splice(start..self.head, "");
                } else {
                    self.splice(selection, "");
                }
                self.preedit = None;
            }
            "delete" => {
                if selection.is_empty() {
                    let end = self.step_right(self.head);
                    self.splice(self.head..end, "");
                } else {
                    self.splice(selection, "");
                }
                self.preedit = None;
            }
            "left" => {
                let target = if mods.shift {
                    if selection.is_empty() {
                        self.step_left(self.head)
                    } else {
                        self.normalized().start
                    }
                } else {
                    self.step_left(if selection.is_empty() { self.head } else { selection.start })
                };
                self.move_to(target, mods.shift);
            }
            "right" => {
                let target = if mods.shift {
                    if selection.is_empty() {
                        self.step_right(self.head)
                    } else {
                        self.normalized().end
                    }
                } else {
                    self.step_right(if selection.is_empty() { self.head } else { selection.end })
                };
                self.move_to(target, mods.shift);
            }
            "home" => {
                if self.multiline {
                    self.move_home_line(mods.shift);
                } else {
                    self.move_to(0, mods.shift);
                }
            }
            "end" => {
                if self.multiline {
                    self.move_end_line(mods.shift);
                } else {
                    let end = self.units_len();
                    self.move_to(end, mods.shift);
                }
            }
            _ => return false,
        }
        true
    }

    fn render_singleline(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let handle = self.focus.clone().expect("Edit focus handle");
        let focused = handle.is_focused(window);
        let range = self.normalized();
        let start = self.byte_of(range.start);
        let finish = self.byte_of(range.end);

        let prefix = self.text[..start].to_owned();
        let picked = self.text[start..finish].to_owned();
        let suffix = self.text[finish..].to_owned();
        let caret_here = range.is_empty();

        let focus_for_click = handle.clone();
        let focus_for_ime = handle.clone();
        let field = cx.entity();

        div()
            .id("niudrop-singleline-edit")
            .size_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .px(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if focused { EDGE_FOCUSED } else { EDGE_IDLE }))
            .bg(rgb(input_bg()))
            .font_family("Microsoft YaHei UI")
            .track_focus(&handle)
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |state, _, window, cx| {
                    let was_focused = focus_for_click.is_focused(window);
                    window.focus(&focus_for_click, cx);
                    if !was_focused {
                        state.tail = 0;
                        state.head = state.units_len();
                    }
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|state, event: &KeyDownEvent, _window, cx| {
                if state.on_key(event, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(INK))
                    .whitespace_nowrap()
                    .child(prefix),
            )
            .when(!picked.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(INK))
                        .whitespace_nowrap()
                        .when(focused, |part| part.bg(rgb(HIGHLIGHT)))
                        .child(picked),
                )
            })
            .when(focused && caret_here, |el| {
                el.child(div().flex_none().w(px(1.2)).h(px(17.)).bg(rgb(INK)))
            })
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(INK))
                    .whitespace_nowrap()
                    .child(suffix),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        window.handle_input(
                            &focus_for_ime,
                            ElementInputHandler::new(bounds, field),
                            cx,
                        );
                    },
                )
                .absolute()
                .size_full(),
            )
            .into_any_element()
    }

    fn render_multiline(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let handle = self.focus.clone().expect("Edit focus handle");
        let focused = handle.is_focused(window);
        let range = self.normalized();
        let sel_start = self.byte_of(range.start);
        let sel_end = self.byte_of(range.end);
        let caret_byte = self.byte_of(self.head);
        let lines = self.layout_lines();
        let total = lines.len().max(1);
        let max_lines = self.max_lines.max(1);
        let visible = total.min(max_lines);
        let max_top = total.saturating_sub(max_lines);
        if self.scroll_top > max_top {
            self.scroll_top = max_top;
        }
        let scroll_top = self.scroll_top;
        let caret_line = Self::line_index_for_byte(&lines, caret_byte);

        let focus_for_click = handle.clone();
        let focus_for_ime = handle.clone();
        let field = cx.entity();

        let mut col = div()
            .w_full()
            .h(px(LINE_H * visible as f32))
            .flex()
            .flex_col()
            .overflow_hidden()
            .pr(px(8.));

        for (line_idx, (start, end)) in lines.iter().enumerate().skip(scroll_top).take(visible) {
            let line = &self.text[*start..*end];
            let mut row = div()
                .h(px(LINE_H))
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(13.))
                .text_color(rgb(INK));

            if !range.is_empty() {
                let a = (*start).max(sel_start).min(*end);
                let b = (*start).max(sel_end).min(*end);
                if a < b {
                    let prefix = line[..a - *start].to_owned();
                    let picked = line[a - *start..b - *start].to_owned();
                    let suffix = line[b - *start..].to_owned();
                    row = row.child(prefix);
                    row = row.child(
                        div()
                            .whitespace_nowrap()
                            .when(focused, |part| part.bg(rgb(HIGHLIGHT)))
                            .child(picked),
                    );
                    row = row.child(suffix);
                } else {
                    row = row.child(line.to_owned());
                }
            } else if focused && line_idx == caret_line {
                let cb = caret_byte.clamp(*start, *end);
                let before = line[..cb - *start].to_owned();
                let after = line[cb - *start..].to_owned();
                row = row
                    .child(before)
                    .child(div().flex_none().w(px(1.2)).h(px(17.)).bg(rgb(INK)))
                    .child(after);
            } else {
                row = row.child(line.to_owned());
            }
            col = col.child(row);
        }

        let box_h = 16.0 + LINE_H * visible as f32;
        let mut root = div()
            .id("niudrop-multiline-edit")
            .relative()
            .w_full()
            .h(px(box_h))
            .overflow_hidden()
            .px(px(10.))
            .py(px(FIELD_PAD_Y))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if focused { EDGE_FOCUSED } else { EDGE_IDLE }))
            .bg(rgb(input_bg()))
            .font_family("Microsoft YaHei UI")
            .track_focus(&handle)
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |state, _, window, cx| {
                    let was_focused = focus_for_click.is_focused(window);
                    window.focus(&focus_for_click, cx);
                    if !was_focused {
                        state.tail = 0;
                        state.head = state.units_len();
                    }
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|state, event: &KeyDownEvent, _window, cx| {
                if state.on_key(event, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(|state, event: &ScrollEvent, _window, cx| {
                if !state.multiline {
                    return;
                }
                let dy = match event.delta {
                    ScrollDelta::Lines(p) => p.y,
                    ScrollDelta::Pixels(p) => p.y.as_f32() / LINE_H,
                };
                if dy == 0.0 {
                    return;
                }
                let total = state.layout_lines().len();
                let max_top = total.saturating_sub(state.max_lines.max(1));
                let next = (state.scroll_top as f32 - dy).round() as i64;
                let next = next.clamp(0, max_top as i64) as usize;
                if next != state.scroll_top {
                    state.scroll_top = next;
                    cx.notify();
                }
            }))
            .child(col);

        if total > visible {
            let track_h = LINE_H * visible as f32;
            let thumb_h = (track_h * visible as f32 / total as f32).clamp(16.0, track_h);
            let ratio = if total > visible {
                scroll_top as f32 / (total - visible) as f32
            } else {
                0.0
            };
            let thumb_top = (track_h - thumb_h) * ratio;
            root = root.child(
                div()
                    .absolute()
                    .right(px(3.))
                    .top(px(FIELD_PAD_Y + 1.0))
                    .w(px(4.))
                    .h(px(track_h))
                    .rounded_full()
                    .bg(rgb(0xe9e9ee))
                    .child(
                        div()
                            .w_full()
                            .h(px(thumb_h))
                            .mt(px(thumb_top))
                            .rounded_full()
                            .bg(rgb(0xaeacb5)),
                    ),
            );
        }

        root.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    window.handle_input(
                        &focus_for_ime,
                        ElementInputHandler::new(bounds, field),
                        cx,
                    );
                },
            )
            .absolute()
            .size_full(),
        )
        .into_any_element()
    }
}

impl Render for Edit {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.multiline {
            self.render_multiline(window, cx)
        } else {
            self.render_singleline(window, cx)
        }
    }
}

impl EntityInputHandler for Edit {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let start = self.clamp_unit(range.start);
        let end = self.clamp_unit(range.end.max(start));
        *actual = Some(start..end);
        Some(self.text[self.byte_of(start)..self.byte_of(end)].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.normalized(),
            reversed: self.tail > self.head,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.preedit.clone()
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.preedit = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let span = self.replacement_span(range);
        self.splice(span, text);
        self.preedit = None;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let span = self.replacement_span(range);
        let inserted = self.splice(span, text);
        self.preedit = if text.is_empty() {
            None
        } else {
            Some(inserted.clone())
        };
        if let Some(within) = selected {
            let from = self.clamp_unit(inserted.start + within.start);
            let to = self.clamp_unit(inserted.start + within.end);
            self.tail = from;
            self.head = to;
            self.sync_scroll();
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.head)
    }
}

#[cfg(test)]
mod tests {
    use super::Edit;

    #[test]
    fn ime_composition_replaces_previous_preedit_when_range_is_none() {
        let mut edit = Edit::default();
        for text in ["n", "ni", "nih"] {
            let span = edit.replacement_span(None);
            let inserted = edit.splice(span, text);
            edit.preedit = Some(inserted);
        }
        assert_eq!(edit.text, "nih");
        let span = edit.replacement_span(None);
        edit.splice(span, "你好");
        edit.preedit = None;
        assert_eq!(edit.text, "你好");
    }
}