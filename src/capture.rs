//! 屏幕采集：基于 windows-capture（Windows Graphics Capture）。
//!
//! 采集线程持续产出两样东西：
//! * 预览帧（降采样，供界面实时显示）；
//! * 最近一帧的完整像素（供"开始采集"时在本地裁剪选区）。
//!
//! 之所以不用"请求下一帧再裁剪"的方式：WGC 只在窗口内容变化时才交付帧，
//! 画面静止时会一直等不到帧，采集就卡住了。

use std::{
    error::Error,
    sync::{Arc, Mutex},
    time::Duration,
};

use windows_capture::{
    capture::{CaptureControl, Context, GraphicsCaptureApiHandler},
    frame::Frame,
    graphics_capture_api::InternalCaptureControl,
    monitor::Monitor,
    settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        GraphicsCaptureItemType, MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    },
    window::Window,
};

/// 预览帧的最大宽度，限制 UI 上传开销。
const PREVIEW_MAX_WIDTH: u32 = 640;
/// 帧更新间隔（OS 侧节流，非固定帧率）。30 ms ≈ 33 FPS，留一点余量保证不低于 30。
const FRAME_INTERVAL: Duration = Duration::from_millis(30);

/// 一帧 BGRA8 像素数据（与 WGC 交付、gpui 上传的字节序一致，无需通道转换）。
#[derive(Clone)]
pub struct FrameData {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// 采集区域，单位为帧像素（左上角原点）。
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// 采集目标：整个屏幕，或某一个窗口（例如模拟器）。
pub enum Target {
    Monitor,
    Window(Window),
}

/// 可被选择的窗口条目。
pub struct WindowEntry {
    pub window: Window,
    pub title: String,
    pub process: String,
    area: i64,
}

#[derive(Default)]
struct Shared {
    frame_size: (u32, u32),
    preview: Option<FrameData>,
    preview_version: u64,
    /// 最近一帧完整像素。用 `Arc` 共享，识别线程直接引用，不必再拷一份。
    full: Option<Arc<FrameData>>,
    full_version: u64,
    error: Option<String>,
}

#[derive(Default)]
pub struct PollResult {
    pub preview: Option<FrameData>,
    pub version: u64,
    pub error: Option<String>,
}

/// 采集会话句柄。
pub struct ScreenCapture {
    shared: Arc<Mutex<Shared>>,
    label: String,
    control: CaptureControl<ScreenHandler, Box<dyn Error + Send + Sync>>,
}

impl ScreenCapture {
    pub fn start(target: Target) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (label, control) = match target {
            Target::Monitor => {
                let monitor = Monitor::primary()?;
                let control = start_session(monitor, shared.clone())?;
                ("整个屏幕".to_string(), control)
            }
            Target::Window(window) => {
                let title = window.title().unwrap_or_else(|_| "窗口".to_string());
                let control = start_session(window, shared.clone())?;
                (title, control)
            }
        };

        Ok(Self {
            shared,
            label,
            control,
        })
    }

    /// 采集目标名称，用于界面显示。
    pub fn label(&self) -> &str {
        &self.label
    }

    /// 停止采集（切换目标时使用）。
    pub fn stop(self) {
        let _ = self.control.stop();
    }

    pub fn frame_size(&self) -> (u32, u32) {
        self.shared
            .lock()
            .map(|shared| shared.frame_size)
            .unwrap_or_default()
    }

    /// 取最近的完整帧（采集时在本地裁剪用）。
    pub fn latest_full(&self) -> Option<Arc<FrameData>> {
        self.shared.lock().ok().and_then(|shared| shared.full.clone())
    }

    /// 只在有新帧时返回完整帧的共享引用（自动识别按帧触发，不重复拷贝像素）。
    pub fn full_snapshot(&self, seen: u64) -> Option<(u64, Arc<FrameData>)> {
        let shared = self.shared.lock().ok()?;
        if shared.full_version == seen {
            return None;
        }
        let full = shared.full.clone()?;
        Some((shared.full_version, full))
    }

    /// 取回比 `seen` 更新的预览帧。
    pub fn poll(&self, seen: u64) -> PollResult {
        let Ok(mut shared) = self.shared.lock() else {
            return PollResult::default();
        };

        let mut result = PollResult {
            error: shared.error.take(),
            ..Default::default()
        };

        if shared.preview_version != seen {
            result.preview = shared.preview.take();
            result.version = shared.preview_version;
        }
        result
    }
}

/// 从整帧里裁出选区，得到一张可以直接送进识别算法的图。
pub fn crop_region(frame: &FrameData, region: Region) -> FrameData {
    let x0 = region.x.min(frame.width.saturating_sub(1));
    let y0 = region.y.min(frame.height.saturating_sub(1));
    let width = region.width.clamp(1, frame.width.saturating_sub(x0).max(1));
    let height = region.height.clamp(1, frame.height.saturating_sub(y0).max(1));

    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for row in 0..height {
        let start = (((y0 + row) * frame.width + x0) * 4) as usize;
        bgra.extend_from_slice(&frame.bgra[start..start + (width * 4) as usize]);
    }

    FrameData {
        width,
        height,
        bgra,
    }
}

fn start_session<T>(
    item: T,
    shared: Arc<Mutex<Shared>>,
) -> Result<CaptureControl<ScreenHandler, Box<dyn Error + Send + Sync>>, Box<dyn Error + Send + Sync>>
where
    T: TryInto<GraphicsCaptureItemType> + Send + 'static,
    T::Error: Into<Box<dyn Error + Send + Sync>>,
{
    let settings = Settings::new(
        item,
        CursorCaptureSettings::WithoutCursor,
        DrawBorderSettings::WithoutBorder,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Custom(FRAME_INTERVAL),
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        shared,
    );
    Ok(ScreenHandler::start_free_threaded(settings)?)
}

/// 枚举当前可采集的窗口（排除本程序自身与过小的窗口），按面积从大到小排序。
pub fn list_windows() -> Vec<WindowEntry> {
    let own_process = std::process::id();

    let mut entries: Vec<WindowEntry> = Window::enumerate()
        .unwrap_or_default()
        .into_iter()
        .filter(|window| window.is_valid())
        .filter_map(|window| {
            if window.process_id().ok() == Some(own_process) {
                return None;
            }

            let title = window.title().ok()?;
            if title.trim().is_empty() {
                return None;
            }

            // 隐藏 / 辅助窗口通常很小，采不到画面，直接过滤
            let width = window.width().unwrap_or(0);
            let height = window.height().unwrap_or(0);
            if width < 80 || height < 80 {
                return None;
            }

            Some(WindowEntry {
                window,
                title,
                process: window.process_name().unwrap_or_default(),
                area: width as i64 * height as i64,
            })
        })
        .collect();

    entries.sort_by_key(|entry| -entry.area);
    entries
}

/// 按标题或进程名（不区分大小写）查找窗口，例如 `"mumu"`，优先取面积最大的那个。
pub fn find_window(keyword: &str) -> Option<Window> {
    let keyword = keyword.to_lowercase();

    list_windows()
        .into_iter()
        .find(|entry| {
            entry.title.to_lowercase().contains(&keyword)
                || entry.process.to_lowercase().contains(&keyword)
        })
        .map(|entry| entry.window)
}

struct ScreenHandler {
    shared: Arc<Mutex<Shared>>,
    scratch: Vec<u8>,
}

impl GraphicsCaptureApiHandler for ScreenHandler {
    type Flags = Arc<Mutex<Shared>>;
    type Error = Box<dyn Error + Send + Sync>;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self {
            shared: ctx.flags,
            scratch: Vec::new(),
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        let size = (frame.width(), frame.height());
        if let Ok(mut shared) = self.shared.lock() {
            shared.frame_size = size;
        }

        match read_frame(frame, &mut self.scratch) {
            Ok((preview, full)) => {
                if let Ok(mut shared) = self.shared.lock() {
                    shared.preview = Some(preview);
                    shared.preview_version = shared.preview_version.wrapping_add(1);
                    shared.full = Some(Arc::new(full));
                    shared.full_version = shared.full_version.wrapping_add(1);
                }
            }
            Err(err) => {
                if let Ok(mut shared) = self.shared.lock() {
                    shared.error = Some(err.to_string());
                }
            }
        }

        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        if let Ok(mut shared) = self.shared.lock() {
            shared.error = Some("采集会话已结束".into());
        }
        Ok(())
    }
}

/// 一次取帧管线同时产出完整帧与降采样预览（只做一次 GPU→CPU 拷贝）。
fn read_frame(
    frame: &mut Frame,
    scratch: &mut Vec<u8>,
) -> Result<(FrameData, FrameData), Box<dyn Error + Send + Sync>> {
    let buffer = frame.buffer()?;
    let (width, height) = (buffer.width(), buffer.height());
    let source = buffer.as_nopadding_buffer(scratch);

    let full = FrameData {
        width,
        height,
        bgra: source.to_vec(),
    };

    let target_width = width.min(PREVIEW_MAX_WIDTH).max(1);
    let target_height = ((height as f32 * target_width as f32 / width as f32).round() as u32).max(1);

    // 最近邻降采样：只为了界面预览，不值得上采样质量算法
    let mut bgra = Vec::with_capacity((target_width * target_height * 4) as usize);
    for row in 0..target_height {
        let source_row = ((row as f32 * height as f32 / target_height as f32) as u32).min(height - 1);
        for col in 0..target_width {
            let source_col =
                ((col as f32 * width as f32 / target_width as f32) as u32).min(width - 1);
            let index = ((source_row * width + source_col) * 4) as usize;
            bgra.extend_from_slice(&source[index..index + 4]);
        }
    }

    Ok((
        FrameData {
            width: target_width,
            height: target_height,
            bgra,
        },
        full,
    ))
}
