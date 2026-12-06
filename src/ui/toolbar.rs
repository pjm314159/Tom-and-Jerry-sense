//! 工具条：选定范围 / 开始采集 / 清空 / 选窗口。

use gpui::{Context, div, prelude::*, px, rgb};

use crate::{app::SenseApp, ui::theme};

pub fn render(app: &mut SenseApp, cx: &mut Context<SenseApp>) -> impl IntoElement {
    let has_selection = app.selection.is_some();
    let range = match app.selected_region(app.source_size()) {
        Some(region) => format!("{} × {}", region.width, region.height),
        None => "未选定".to_string(),
    };

    div()
        .flex()
        .items_center()
        .gap_2()
        .h(px(28.))
        .child(button("btn-select", "选定范围", false, cx, |this, cx| {
            this.begin_select(cx)
        }))
        .child(button(
            "btn-capture",
            if app.scanning { "停止" } else { "开始采集" },
            true,
            cx,
            |this, cx| this.start_capture(cx),
        ))
        .child(button("btn-clear", "清空", false, cx, |this, cx| this.clear(cx)))
        .child(button("btn-window", "选窗口", false, cx, |this, cx| {
            this.open_window_picker(cx)
        }))
        .child(div().flex_1())
        .child(
            div()
                .text_xs()
                .text_color(rgb(if has_selection {
                    theme::ACCENT
                } else {
                    theme::TEXT_FAINT
                }))
                .child(range),
        )
}

fn button(
    id: &'static str,
    label: &str,
    primary: bool,
    cx: &mut Context<SenseApp>,
    on_click: impl Fn(&mut SenseApp, &mut Context<SenseApp>) + 'static,
) -> impl IntoElement {
    let base = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(28.))
        .px_3()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .hover(|style| style.opacity(0.85))
        .active(|style| style.opacity(0.7))
        .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)));

    if primary {
        base.bg(rgb(theme::ACCENT)).text_color(rgb(0x07130f))
    } else {
        base.bg(rgb(theme::BG_CELL)).text_color(rgb(theme::TEXT))
    }
    .child(label.to_string())
}
