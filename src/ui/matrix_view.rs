//! 3 × 3 二值矩阵：亮 = 1，暗 = 0。

use gpui::{div, prelude::*, px, rgb};

use crate::{app::SenseApp, ui::theme};

pub fn render(app: &SenseApp) -> impl IntoElement {
    let matrix = app.matrix;

    div()
        .flex()
        .items_center()
        .gap_3()
        .child(div().text_xs().text_color(rgb(theme::TEXT_DIM)).child("矩阵"))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .children((0..3).map(|row| {
                    div().flex().gap_1().children((0..3).map(move |col| {
                        let on = matrix.is_some_and(|matrix| matrix[row][col]);
                        div()
                            .size(px(16.))
                            .rounded_sm()
                            .bg(rgb(if on { theme::ACCENT } else { theme::BG_CELL }))
                    }))
                })),
        )
        .child(div().flex_1())
        .child(div().text_xs().text_color(rgb(theme::TEXT_FAINT)).child(
            if app.scanning {
                "查找中…"
            } else if matrix.is_some() {
                "亮 = 1 · 暗 = 0"
            } else {
                "未采集"
            },
        ))
}
