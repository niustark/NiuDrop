use gpui::{div, prelude::*, px, rgb, size, App, Bounds, Context, Render, Window, WindowBounds, WindowOptions};
use gpui_platform::application;

struct Mini;

impl Render for Mini {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size(px(500.))
            .justify_center()
            .items_center()
            .bg(rgb(0x303030))
            .text_color(rgb(0xffffff))
            .text_xl()
            .child("NiuDrop minimal ok")
    }
}

fn main() {
    application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(500.), px(500.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("NiuDrop".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Mini),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

// force relink 2


// relink 3

// relink dump1
// relink args1
