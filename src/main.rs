// Tom & Jerry Sense —— 模拟器画面采集小工具
//
// 结构：
//   app.rs       应用状态与行为
//   capture.rs   屏幕采集（windows-capture）
//   algorithm.rs 3 × 3 二值矩阵算法（当前为占位实现）
//   ui/          界面：标题栏 / 工具条 / 预览 / 矩阵

mod algorithm;
mod app;
mod capture;
mod ui;

use gpui::{App, Application, Bounds, WindowBounds, WindowOptions, prelude::*, px, size};

fn main() {
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(420.), px(500.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(360.), px(420.))),
                titlebar: None,
                focus: true,
                ..Default::default()
            },
            |_window, cx| cx.new(app::SenseApp::new),
        )
        .unwrap();
        cx.on_window_closed(|cx| cx.quit()).detach();
        cx.activate(true);
    });
}
