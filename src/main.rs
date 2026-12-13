// Tom & Jerry Sense —— 模拟器画面采集小工具
//
// 结构：
//   app.rs       应用状态与行为
//   capture.rs   屏幕采集（windows-capture）
//   grid.rs      3 × 3 数字格识别算法
//   vision.rs    图像基础算子
//   ui/          界面：标题栏 / 工具条 / 预览 / 矩阵

// 纯 GUI 程序：不创建控制台窗口
#![windows_subsystem = "windows"]

use gpui::{App, Bounds, QuitMode, WindowBounds, WindowOptions, prelude::*, px, size};

use tom_and_jerry_sense::app;

fn main() {
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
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
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
