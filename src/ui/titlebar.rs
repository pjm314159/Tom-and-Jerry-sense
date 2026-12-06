//! 无系统边框的自绘标题栏。
//!
//! 注意：拖拽区不能包住最小化/关闭按钮。gpui 的 window control 命中测试按绘制顺序
//! 取第一个命中项，父级的 `Drag` 会盖住子按钮，导致按钮点击变成拖动窗口。
//! 所以这里让「拖拽区」和「窗口按钮」互为兄弟节点。

use gpui::{Div, WindowControlArea, div, prelude::*, px, rgb};

use crate::ui::theme;

pub fn render() -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .h(px(32.))
        .px_3()
        .bg(rgb(theme::BG_HEADER))
        .child(
            div()
                .window_control_area(WindowControlArea::Drag)
                .flex()
                .items_center()
                .gap_2()
                .flex_1()
                .h_full()
                .child(div().size(px(6.)).rounded_full().bg(rgb(theme::ACCENT)))
                .child(div().text_sm().child("Tom & Jerry Sense")),
        )
        .child(window_button(WindowControlArea::Min, "–"))
        .child(window_button(WindowControlArea::Close, "×"))
}

fn window_button(area: WindowControlArea, label: &'static str) -> Div {
    div()
        .window_control_area(area)
        .flex()
        .items_center()
        .justify_center()
        .size(px(22.))
        .rounded_md()
        .text_sm()
        .text_color(rgb(theme::TEXT_DIM))
        .child(label)
}
