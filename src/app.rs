//! 应用状态与行为（不含界面细节）。

use std::{cell::Cell, rc::Rc, sync::Arc, time::{Duration, Instant}};

use gpui::{
    Bounds, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    RenderImage, SharedString, Window, point, px, size,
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
    /// 采集成功时定格的那一帧画面
    pub(crate) frozen_image: Option<Arc<RenderImage>>,
    pub(crate) frame_size: (u32, u32),
    pub(crate) matrix: Option<Matrix>,
    /// 是否正在自动查找（持续识别）
    pub(crate) scanning: bool,
    analyser: Option<Analyser>,
    pub(crate) status: SharedString,
    /// 选区：相对采集画面的比例，窗口缩放时跟着画面一起缩。
    pub(crate) selection: Option<Selection>,
    pub(crate) drag_from: Option<Point<Pixels>>,
    pub(crate) drag_to: Option<Point<Pixels>>,
    /// 预览 canvas 的窗口坐标，用于把鼠标位置换算成局部坐标。
    pub(crate) canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// 画面在 canvas 内的显示矩形（canvas 局部坐标），用于帧像素换算。
    pub(crate) image_rect: Rc<Cell<Bounds<Pixels>>>,
    seen_version: u64,
    seen_full: u64,
    scan_started: Option<Instant>,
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
            frozen_image: None,
            frame_size: (0, 0),
            matrix: None,
            scanning: false,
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
            seen_full: 0,
            scan_started: None,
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
        self.frozen_image = None;
        self.scanning = false;
        self.scan_started = None;
        self.frame_size = (0, 0);
        self.selection = None;
        self.drag_from = None;
        self.drag_to = None;
        self.matrix = None;
        self.seen_version = 0;
        self.seen_full = 0;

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
        // 采集到画面后定格，不再需要刷新
        if self.pumping || self.capture.is_none() || (self.frozen_image.is_some() && !self.scanning)
        {
            return;
        }
        self.pumping = true;
        cx.on_next_frame(window, |this, window, cx| this.pump(window, cx));
    }

    fn pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.capture.is_none() {
            self.pumping = false;
            return;
        }

        let result = match self.capture.as_ref() {
            Some(capture) => capture.poll(self.seen_version),
            None => return,
        };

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

        if self.scanning {
            self.scan_once(cx);
        }

        cx.on_next_frame(window, |this, window, cx| this.pump(window, cx));
    }

    /// 自动识别一轮：有新帧就裁出选区跑一次算法，识别到就定格并停止。
    fn scan_once(&mut self, cx: &mut Context<Self>) {
        let snapshot = self
            .capture
            .as_ref()
            .and_then(|capture| capture.full_snapshot(self.seen_full));

        if let Some((version, full)) = snapshot {
            self.seen_full = version;

            if let Some(region) = self.selected_region((full.width, full.height)) {
                let crop = capture::crop_region(&full, region);
                if let Some(read) = self.analyser.as_ref().and_then(|a| a.read(&crop)) {
                    self.matrix = Some(algorithm::to_matrix(&read));
                    // 定格显示"采集到的这一帧"
                    self.frozen_image = crate::ui::preview::to_render_image(&full);
                    self.scanning = false;
                    self.scan_started = None;
                    self.status = format!(
                        "已采集并停止 · 命中 {} / 9 · 置信度 {:.2}",
                        read.filled, read.confidence
                    )
                    .into();
                    cx.notify();
                    return;
                }
            }
        }

        // 一直找不到就超时，避免无限空转
        if self
            .scan_started
            .is_some_and(|started| started.elapsed() > Duration::from_secs(15))
        {
            self.scanning = false;
            self.scan_started = None;
            self.status = "15 秒内没找到 3×3 数字格，已停止".into();
            cx.notify();
        }
    }

    pub fn begin_select(&mut self, cx: &mut Context<Self>) {
        self.drag_from = None;
        self.drag_to = None;
        // 重新框选时解除定格，回到实时画面
        self.frozen_image = None;
        self.scanning = false;
        self.scan_started = None;
        self.pumping = false;
        self.status = "在预览区按住左键拖拽框选".into();
        cx.notify();
    }

    pub fn on_mouse_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left {
            return;
        }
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
            // 存成相对画面的比例，窗口缩放时选区跟着画面一起缩，不会漂
            match Selection::from_local(rect, self.image_rect.get()) {
                Some(selection) => {
                    self.selection = Some(selection);
                    self.status = match self.selected_region(self.source_size()) {
                        Some(region) => {
                            format!("范围 {} × {} px（采集像素）", region.width, region.height)
                                .into()
                        }
                        None => "选区不在画面内".into(),
                    };
                }
                None => self.status = "选区不在画面内".into(),
            }
        }
        cx.notify();
    }

    /// 开始 / 停止自动识别采集。
    pub fn start_capture(&mut self, cx: &mut Context<Self>) {
        if self.scanning {
            self.scanning = false;
            self.scan_started = None;
            self.status = "已停止查找".into();
            cx.notify();
            return;
        }

        if self.capture.is_none() {
            self.status = "采集未启动".into();
            cx.notify();
            return;
        }
        if self.analyser.is_none() {
            self.status = "算法模板库加载失败".into();
            cx.notify();
            return;
        }
        if self.selection.is_none() {
            self.status = "请先框选采集范围".into();
            cx.notify();
            return;
        }

        // 进入自动查找：每来一帧识别一次，识别到就定格并停止
        self.frozen_image = None;
        self.matrix = None;
        self.scanning = true;
        self.scan_started = Some(Instant::now());
        self.seen_full = 0;
        self.pumping = false;
        self.status = "查找中 · 自动识别 3×3，识别到立即停止".into();
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.selection = None;
        self.matrix = None;
        self.frozen_image = None;
        self.scanning = false;
        self.scan_started = None;
        self.pumping = false;
        self.status = "已清空".into();
        cx.notify();
    }

    fn to_local(&self, position: Point<Pixels>) -> Point<Pixels> {
        let origin = self.canvas_bounds.get().origin;
        point(position.x - origin.x, position.y - origin.y)
    }

    /// 采集源的原始帧尺寸（预览帧是降采样过的，尺寸不同）。
    pub(crate) fn source_size(&self) -> (u32, u32) {
        match self.capture.as_ref().map(ScreenCapture::frame_size) {
            Some(size) if size.0 > 0 && size.1 > 0 => size,
            _ => self.frame_size,
        }
    }

    /// 把选区换算成 `frame_size` 尺寸下的像素区域。
    ///
    /// 注意要传目标帧的尺寸：预览帧是降采样过的，和全分辨率帧像素数不同。
    pub(crate) fn selected_region(&self, frame_size: (u32, u32)) -> Option<Region> {
        self.selection?.to_region(frame_size)
    }
}

/// 选区：以「相对采集画面的比例」保存（0..1，左上角原点）。
///
/// 存比例而不是界面像素，窗口缩放 / 预览区尺寸变化时，选区仍框住同一块画面。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Selection {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl Selection {
    /// 画布局部坐标的矩形 → 相对画面的比例。
    pub(crate) fn from_local(rect: Bounds<Pixels>, image: Bounds<Pixels>) -> Option<Self> {
        let width = f32::from(image.size.width);
        let height = f32::from(image.size.height);
        if width <= 1. || height <= 1. {
            return None;
        }

        let to_ratio = |value: f32, origin: Pixels, extent: f32| {
            ((value - f32::from(origin)) / extent).clamp(0., 1.)
        };

        let left = f32::from(rect.origin.x);
        let top = f32::from(rect.origin.y);
        let x0 = to_ratio(left, image.origin.x, width);
        let y0 = to_ratio(top, image.origin.y, height);
        let x1 = to_ratio(left + f32::from(rect.size.width), image.origin.x, width);
        let y1 = to_ratio(top + f32::from(rect.size.height), image.origin.y, height);

        if x1 <= x0 || y1 <= y0 {
            return None;
        }

        Some(Self { x0, y0, x1, y1 })
    }

    /// 换算成 `image`（画布局部坐标）内的矩形，用于绘制。
    pub(crate) fn to_bounds(self, image: Bounds<Pixels>) -> Bounds<Pixels> {
        let origin_x = f32::from(image.origin.x);
        let origin_y = f32::from(image.origin.y);
        let width = f32::from(image.size.width);
        let height = f32::from(image.size.height);

        let left = origin_x + self.x0 * width;
        let top = origin_y + self.y0 * height;
        let right = origin_x + self.x1 * width;
        let bottom = origin_y + self.y1 * height;

        Bounds {
            origin: point(px(left), px(top)),
            size: size(px((right - left).max(0.)), px((bottom - top).max(0.))),
        }
    }

    /// 换算成 `frame_size` 尺寸下的像素区域，用于裁剪识别。
    pub(crate) fn to_region(self, frame_size: (u32, u32)) -> Option<Region> {
        let (frame_width, frame_height) = frame_size;
        if frame_width == 0 || frame_height == 0 {
            return None;
        }

        let x = (self.x0 * frame_width as f32) as u32;
        let y = (self.y0 * frame_height as f32) as u32;
        let right = (self.x1 * frame_width as f32) as u32;
        let bottom = (self.y1 * frame_height as f32) as u32;

        if right <= x || bottom <= y {
            return None;
        }

        let x = x.min(frame_width - 1);
        let y = y.min(frame_height - 1);

        Some(Region {
            x,
            y,
            width: (right - x).max(1).min(frame_width - x),
            height: (bottom - y).max(1).min(frame_height - y),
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
