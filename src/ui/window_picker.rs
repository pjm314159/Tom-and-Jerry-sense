//! 采集目标选择浮层：列出当前窗口，选中即切换采集目标。

use gpui::{AnyElement, Context, Div, SharedString, div, prelude::*, px, rgba, rgb};

use crate::{app::SenseApp, ui::theme};

pub fn render(app: &mut SenseApp, cx: &mut Context<SenseApp>) -> Option<Div> {
    let entries = app.window_picker.as_ref()?;

    let rows: Vec<AnyElement> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            div()
                .id(SharedString::from(format!("picker-{index}")))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::BG_CELL)))
                .on_click(cx.listener(move |this, _, _, cx| this.choose_window(index, cx)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::TEXT))
                                .truncate()
                                .child(entry.title.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_FAINT))
                                .child(entry.process.clone()),
                        ),
                )
                .into_any_element()
        })
        .collect();

    let empty = rows.is_empty();

    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x05070ad0))
            .child(
                div()
                    .w(px(330.))
                    .max_h(px(420.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(theme::BG_HEADER))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_sm().child("选择采集窗口"))
                            .child(
                                div()
                                    .id("picker-close")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(22.))
                                    .rounded_md()
                                    .text_sm()
                                    .text_color(rgb(theme::TEXT_DIM))
                                    .cursor_pointer()
                                    .hover(|style| {
                                        style.bg(rgb(theme::BG_CELL)).text_color(rgb(theme::TEXT))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_window_picker(cx)
                                    }))
                                    .child("×"),
                            ),
                    )
                    .child(
                        div()
                            .id("picker-list")
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .overflow_y_scroll()
                            .children(rows)
                            .children(if empty {
                                Some(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme::TEXT_FAINT))
                                        .child("没有可用窗口"),
                                )
                            } else {
                                None
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_FAINT))
                            .child("只会采集选中的那个窗口，MuMu 模拟器请选 MuMuPlayer 窗口"),
                    ),
            ),
    )
}
