//! 应用状态与行为（不含界面细节）。

use std::{cell::Cell, rc::Rc, sync::Arc, time::{Duration, Instant}};

use gpui::{
    Bounds, Context, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage,
    SharedString, Window, point, px, size,
};

use crate::{
    algorithm::{self, Analyser, Matrix},
    capture::{self, Region, ScreenCapture, Target, WindowEntry},
};

pub struct SenseApp {
    pub(crate) capture: Option<ScreenCapture>,
    pub(crate) target_label: SharedString,
    pub(crate) window_picker: Option<Vec<WindowEntry>>,
    pub(crate) preview_image: Option<Arc<RenderImage>>,
    pub(crate) frame_size: (u32, u32),
    pub(crate) matrix: Option<Matrix>,
    analyser: Option<Analyser>,
    pub(crate) status: SharedString,
    pub(crate) selection: Option<Bounds<Pixels>>,
    pub(crate) drag_from: Option<Point<Pixels>>,
    pub(crate) drag_to: Option<Point<Pixels>>,
    /// 预览 canvas 的窗口坐标，用于把鼠标位置换算成局部坐标。
    pub(crate) canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// 画面在 canvas 内的显示矩形（canvas 局部坐标），用于帧像素换算。
    pub(crate) image_rect: Rc<Cell<Bounds<Pixels>>>,
    seen_version: u64,
    pumping: bool,
    /// 连接目标后等待第一帧的计时，用于提示「该窗口没有画面」
    connected_at: Option<Instant>,
}

impl SenseApp {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let analyser = match Analyser::load() {
            Ok(analyser) => Some(analyser),
            Err(_) => None,
        };

        let mut app = Self {
            capture: None,
            target_label: "未连接".into(),
            window_picker: None,
            preview_image: None,
            frame_size: (0, 0),
            matrix: None,
            analyser,
            status: "初始化…".into(),
            selection: None,
            drag_from: None,
            drag_to: None,
            canvas_bounds: Rc::new(Cell::new(Bounds {
                origin: point(px(0.), px(0.)),
                size: size(px(0.), px(0.)),
            })),
            image_rect: Rc::new(Cell::new(Bounds {
                origin: point(px(0.), px(0.)),
                size: size(px(0.), px(0.)),
            })),
            seen_version: 0,
            pumping: false,
            connected_at: None,
        };

        // 优先自动挂上 MuMu 模拟器窗口，找不到再退化成整屏采集
        // SENSE_TARGET 可覆盖自动识别（调试用，例如 SENSE_TARGET=ColorProbe）
        let keyword = std::env::var("SENSE_TARGET").unwrap_or_else(|_| "mumu".to_string());
        match capture::find_window(&keyword) {
            Some(window) => app.connect(Target::Window(window), cx),
            None => {
                app.connect(Target::Monitor, cx);
                if app.capture.is_some() {
                    app.status = "未找到 MuMu 窗口，暂采整个屏幕 · 点「选窗口」更换".into();
                }
            }
        }

        app
    }

    /// 切换采集目标：停掉旧会话，重新开始。
    fn connect(&mut self, target: Target, cx: &mut Context<Self>) {
        if let Some(previous) = self.capture.take() {
            previous.stop();
        }

        self.pumping = false;
        self.preview_image = None;
        self.frame_size = (0, 0);
        self.selection = None;
        self.drag_from = None;
        self.drag_to = None;
        self.matrix = None;
        self.seen_version = 0;

        match ScreenCapture::start(target) {
            Ok(capture) => {
                let label = capture.label().to_string();
                self.frame_size = capture.frame_size();
                self.target_label = label.clone().into();
                self.capture = Some(capture);
                self.status = format!("已连接 · {label} · 拖拽框选采集范围").into();
                self.connected_at = Some(Instant::now());
            }
            Err(err) => {
                self.target_label = "未连接".into();
                self.status = format!("采集启动失败：{err}").into();
                self.connected_at = None;
            }
        }

        cx.notify();
    }

    pub fn open_window_picker(&mut self, cx: &mut Context<Self>) {
        let windows = capture::list_windows();
        self.status = format!("找到 {} 个窗口，选择要采集的目标", windows.len()).into();
        self.window_picker = Some(windows);
        cx.notify();
    }

    pub fn close_window_picker(&mut self, cx: &mut Context<Self>) {
        self.window_picker = None;
        cx.notify();
    }

    pub fn choose_window(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(entries) = self.window_picker.take() else {
            return;
        };

        match entries.into_iter().nth(index) {
            Some(entry) => self.connect(Target::Window(entry.window), cx),
            None => cx.notify(),
        }
    }

    /// 每帧拉取一次采集结果（保证窗口持续刷新实时画面）。
    pub fn ensure_pumping(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pumping || self.capture.is_none() {
            return;
        }
        self.pumping = true;
        cx.on_next_frame(window, |this, window, cx| this.pump(window, cx));
    }

    fn pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(capture) = &self.capture else {
            self.pumping = false;
            return;
        };

        let result = capture.poll(self.seen_version);

        if let Some(error) = result.error {
            self.status = format!("采集异常：{error}").into();
            cx.notify();
        }

        if let Some(frame) = result.preview {
            self.frame_size = (frame.width, frame.height);
            self.preview_image = crate::ui::preview::to_render_image(&frame);
            self.seen_version = result.version;
            self.connected_at = None;
            cx.notify();
        } else if self
            .connected_at
            .is_some_and(|since| since.elapsed() > Duration::from_millis(2500))
        {
            // 窗口不可见 / 被最小化时 WGC 不会产出画面，提示换一个目标
            self.connected_at = None;
            let label = self.target_label.to_string();
            self.status = format!("「{label}」没有画面，换一个窗口试试").into();
            cx.notify();
        }

        cx.on_next_frame(window, |this, window, cx| this.pump(window, cx));
    }

    pub fn begin_select(&mut self, cx: &mut Context<Self>) {
        self.drag_from = None;
        self.drag_to = None;
        self.status = "在预览区按住左键拖拽框选".into();
        cx.notify();
    }

    pub fn on_mouse_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let position = self.to_local(event.position);
        self.drag_from = Some(position);
        self.drag_to = Some(position);
        cx.notify();
    }

    pub fn on_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.drag_from.is_none() {
            return;
        }
        self.drag_to = Some(self.to_local(event.position));
        cx.notify();
    }

    pub fn on_mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let (Some(from), Some(to)) = (self.drag_from.take(), self.drag_to.take()) else {
            return;
        };
        let _ = event;

        let rect = rect_between(from, to);
        if f32::from(rect.size.width) < 6. || f32::from(rect.size.height) < 6. {
            self.status = "框选太小，请重新拖拽".into();
        } else {
            self.selection = Some(rect);
            self.status = match self.selected_region(self.frame_size) {
                Some(region) => format!(
                    "范围 {} × {} px · 帧区块 {} × {}",
                    f32::from(rect.size.width) as i32,
                    f32::from(rect.size.height) as i32,
                    region.width,
                    region.height
                )
                .into(),
                None => "选区不在画面内".into(),
            };
        }
        cx.notify();
    }

    pub fn start_capture(&mut self, cx: &mut Context<Self>) {
        let Some(capture) = &self.capture else {
            self.status = "采集未启动".into();
            cx.notify();
            return;
        };

        let Some(full) = capture.latest_full() else {
            self.status = "还没有画面，稍后再试".into();
            cx.notify();
            return;
        };

        let Some(region) = self.selected_region((full.width, full.height)) else {
            self.status = if self.selection.is_some() {
                "选区不在画面内".into()
            } else {
                "请先框选采集范围".into()
            };
            cx.notify();
            return;
        };

        // 单次采集：从最近的整帧里裁出选区，直接交给识别算法
        let crop = capture::crop_region(&full, region);
        let size = format!("{} × {} px", crop.width, crop.height);

        match self.analyser.as_ref() {
            Some(analyser) => match analyser.read(&crop) {
                Some(read) => {
                    self.matrix = Some(algorithm::to_matrix(&read));
                    self.status = format!(
                        "识别完成 · 命中 {} / 9 · 置信度 {:.2} · {size}",
                        read.filled, read.confidence
                    )
                    .into();
                }
                None => {
                    self.matrix = None;
                    self.status = format!("未识别到 3×3 数字格 · {size}").into();
                }
            },
            None => {
                self.matrix = None;
                self.status = "算法模板库加载失败".into();
            }
        }

        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.selection = None;
        self.matrix = None;
        self.status = "已清空".into();
        cx.notify();
    }

    fn to_local(&self, position: Point<Pixels>) -> Point<Pixels> {
        let origin = self.canvas_bounds.get().origin;
        point(position.x - origin.x, position.y - origin.y)
    }

    /// 把界面上框选的矩形换算成 `frame_size` 尺寸下的像素区域。
    ///
    /// 注意要传目标帧的尺寸：预览帧是降采样过的，和全分辨率帧像素数不同。
    pub(crate) fn selected_region(&self, frame_size: (u32, u32)) -> Option<Region> {
        let selection = self.selection?;
        let rect = self.image_rect.get();
        let (frame_width, frame_height) = frame_size;
        if frame_width == 0 || frame_height == 0 {
            return None;
        }

        let rect_width = f32::from(rect.size.width);
        let rect_height = f32::from(rect.size.height);
        if rect_width <= 1. || rect_height <= 1. {
            return None;
        }

        let to_ratio = |value: f32, origin: Pixels, extent: f32| {
            ((value - f32::from(origin)) / extent).clamp(0., 1.)
        };

        let x0 = to_ratio(f32::from(selection.origin.x), rect.origin.x, rect_width);
        let y0 = to_ratio(f32::from(selection.origin.y), rect.origin.y, rect_height);
        let x1 = to_ratio(
            f32::from(selection.origin.x) + f32::from(selection.size.width),
            rect.origin.x,
            rect_width,
        );
        let y1 = to_ratio(
            f32::from(selection.origin.y) + f32::from(selection.size.height),
            rect.origin.y,
            rect_height,
        );

        if x1 <= x0 || y1 <= y0 {
            return None;
        }

        let x = (x0 * frame_width as f32) as u32;
        let y = (y0 * frame_height as f32) as u32;
        let right = (x1 * frame_width as f32) as u32;
        let bottom = (y1 * frame_height as f32) as u32;

        Some(Region {
            x: x.min(frame_width - 1),
            y: y.min(frame_height - 1),
            width: right.saturating_sub(x).max(1).min(frame_width - x),
            height: bottom.saturating_sub(y).max(1).min(frame_height - y),
        })
    }
}

pub(crate) fn rect_between(a: Point<Pixels>, b: Point<Pixels>) -> Bounds<Pixels> {
    let left = f32::from(a.x).min(f32::from(b.x));
    let top = f32::from(a.y).min(f32::from(b.y));
    let right = f32::from(a.x).max(f32::from(b.x));
    let bottom = f32::from(a.y).max(f32::from(b.y));
    Bounds {
        origin: point(px(left), px(top)),
        size: size(px(right - left), px(bottom - top)),
    }
}

pub(crate) fn clamp_to(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> Bounds<Pixels> {
    let left = f32::from(inner.origin.x).max(f32::from(outer.origin.x));
    let top = f32::from(inner.origin.y).max(f32::from(outer.origin.y));
    let right = (f32::from(inner.origin.x) + f32::from(inner.size.width))
        .min(f32::from(outer.origin.x) + f32::from(outer.size.width));
    let bottom = (f32::from(inner.origin.y) + f32::from(inner.size.height))
        .min(f32::from(outer.origin.y) + f32::from(outer.size.height));
    Bounds {
        origin: point(px(left), px(top)),
        size: size(px((right - left).max(0.)), px((bottom - top).max(0.))),
    }
}
