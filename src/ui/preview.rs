//! 预览区：显示实时画面、处理框选、绘制选区。

use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui::{
    Bounds, Context, Corners, Div, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PaintQuad, Pixels, RenderImage, Size, Window, canvas, div, point, prelude::*, px, rgb, rgba,
    transparent_black,
};

use crate::{
    app::{Selection, SenseApp, clamp_to, rect_between},
    capture::FrameData,
    ui::theme,
};

/// 把采集帧转成 gpui 可绘制的图像。
///
/// 帧是 BGRA8，gpui 上传纹理时按同样字节序使用，因此这里不做通道交换
/// （交换会导致红蓝互换、整体偏蓝）。`RgbaImage` 只作为字节容器。
pub fn to_render_image(frame: &FrameData) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra.clone())?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

pub fn render(app: &mut SenseApp, cx: &mut Context<SenseApp>) -> impl IntoElement {
    let canvas_bounds = app.canvas_bounds.clone();
    let image_rect = app.image_rect.clone();
    // 采集成功后显示定格的那一帧，否则显示实时画面
    let image = app.frozen_image.clone().or_else(|| app.preview_image.clone());
    let frame_size = app.frame_size;
    let selection = app.selection;
    let dragging = match (app.drag_from, app.drag_to) {
        (Some(from), Some(to)) => Some(rect_between(from, to)),
        _ => None,
    };
    let hint = hint(image.is_some(), selection.is_some());

    div()
        .flex_1()
        .rounded_md()
        .overflow_hidden()
        .bg(rgb(theme::BG_PREVIEW))
        .child(
            div()
                .size_full()
                .child(
                    canvas(
                        move |bounds, _window, _cx| {
                            canvas_bounds.set(bounds);
                        },
                        move |bounds, _state, window, _cx| {
                            paint(window, bounds, image, frame_size, selection, dragging, image_rect);
                        },
                    )
                    .size_full(),
                )
                .children(hint)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                        this.on_mouse_down(event, cx)
                    }),
                )
                .on_mouse_move(
                    cx.listener(|this, event: &MouseMoveEvent, _window, cx| {
                        this.on_mouse_move(event, cx)
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseUpEvent, _window, cx| {
                        this.on_mouse_up(event, cx)
                    }),
                ),
        )
}

fn hint(has_image: bool, has_selection: bool) -> Option<Div> {
    let text = if !has_image {
        "等待画面…"
    } else if !has_selection {
        "拖拽框选采集范围"
    } else {
        return None;
    };

    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(rgb(theme::TEXT_FAINT))
            .child(text),
    )
}

fn paint(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    image: Option<Arc<RenderImage>>,
    frame_size: (u32, u32),
    selection: Option<Selection>,
    dragging: Option<Bounds<Pixels>>,
    image_rect: Rc<Cell<Bounds<Pixels>>>,
) {
    let local = fit_rect(bounds.size, frame_size);
    image_rect.set(local);

    let target = Bounds {
        origin: point(bounds.origin.x + local.origin.x, bounds.origin.y + local.origin.y),
        size: local.size,
    };

    if let Some(image) = image {
        window
            .paint_image(target, target, Corners::all(px(2.)), 0., image, 0, false)
            .ok();
    }

    if let Some(selection) = selection {
        // 按当帧的显示矩形换算，窗口缩放后选区仍框住同一块画面
        let placed = selection.to_bounds(local);
        let rect = clamp_to(
            Bounds {
                origin: point(
                    bounds.origin.x + placed.origin.x,
                    bounds.origin.y + placed.origin.y,
                ),
                size: placed.size,
            },
            bounds,
        );
        dim_outside(window, bounds, rect);
        window.paint_quad(
            PaintQuad::new(rect)
                .corner_radii(px(1.))
                .background(rgba(0x4fd1a514))
                .border_widths(px(1.))
                .border_color(rgb(theme::ACCENT)),
        );
    }

    if let Some(dragging) = dragging {
        let rect = clamp_to(
            Bounds {
                origin: point(
                    bounds.origin.x + dragging.origin.x,
                    bounds.origin.y + dragging.origin.y,
                ),
                size: dragging.size,
            },
            bounds,
        );
        window.paint_quad(
            PaintQuad::new(rect)
                .corner_radii(px(1.))
                .background(rgba(0x4fd1a51f))
                .border_widths(px(1.))
                .border_color(rgb(theme::ACCENT)),
        );
    }
}

/// 画面按等比例居中放进预览区。
fn fit_rect(canvas: Size<Pixels>, frame_size: (u32, u32)) -> Bounds<Pixels> {
    let canvas_width = f32::from(canvas.width);
    let canvas_height = f32::from(canvas.height);
    let (frame_width, frame_height) = (frame_size.0 as f32, frame_size.1 as f32);

    if frame_width <= 0.
        || frame_height <= 0.
        || canvas_width <= 0.
        || canvas_height <= 0.
    {
        return Bounds {
            origin: point(px(0.), px(0.)),
            size: canvas,
        };
    }

    let scale = (canvas_width / frame_width).min(canvas_height / frame_height);
    let width = frame_width * scale;
    let height = frame_height * scale;

    Bounds {
        origin: point(px((canvas_width - width) / 2.), px((canvas_height - height) / 2.)),
        size: gpui::size(px(width), px(height)),
    }
}

/// 选区之外压暗，突出采集范围。
fn dim_outside(window: &mut Window, bounds: Bounds<Pixels>, rect: Bounds<Pixels>) {
    let outer_left = f32::from(bounds.origin.x);
    let outer_top = f32::from(bounds.origin.y);
    let outer_right = outer_left + f32::from(bounds.size.width);
    let outer_bottom = outer_top + f32::from(bounds.size.height);

    let left = f32::from(rect.origin.x);
    let top = f32::from(rect.origin.y);
    let right = left + f32::from(rect.size.width);
    let bottom = top + f32::from(rect.size.height);

    for (l, t, r, b) in [
        (outer_left, outer_top, outer_right, top),
        (outer_left, bottom, outer_right, outer_bottom),
        (outer_left, top, left, bottom),
        (right, top, outer_right, bottom),
    ] {
        if r <= l || b <= t {
            continue;
        }
        window.paint_quad(
            PaintQuad::new(Bounds {
                origin: point(px(l), px(t)),
                size: gpui::size(px(r - l), px(b - t)),
            })
            .corner_radii(px(0.))
            .background(rgba(0x05070a99))
            .border_widths(px(0.))
            .border_color(transparent_black()),
        );
    }
}
