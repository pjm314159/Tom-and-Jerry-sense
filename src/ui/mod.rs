//! 界面层：只负责把 `SenseApp` 的状态画出来。

pub mod matrix_view;
pub mod preview;
pub mod theme;
pub mod titlebar;
pub mod toolbar;
pub mod window_picker;

use gpui::{Context, Render, SharedString, Window, div, prelude::*, px, rgb};

use crate::app::SenseApp;

impl Render for SenseApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_pumping(window, cx);

        let picker = window_picker::render(self, cx);
        let status = self.status.clone();

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::TEXT))
            .child(titlebar::render())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap_2()
                    .px_3()
                    .pt_2()
                    .pb_3()
                    .child(toolbar::render(self, cx))
                    .child(preview::render(self, cx))
                    .child(matrix_view::render(self))
                    .child(status_bar(status)),
            )
            .children(picker)
    }
}

fn status_bar(status: SharedString) -> impl IntoElement {
    div()
        .h(px(18.))
        .text_xs()
        .text_color(rgb(theme::TEXT_DIM))
        .whitespace_nowrap()
        .child(status)
}
