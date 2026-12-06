//! 核心算法占位实现。
//!
//! 真正的识别算法后续接入，这里只需要保持「输入一帧图像 → 输出 3 × 3 二值矩阵」的接口。

use crate::capture::FrameData;

/// 3 × 3 二值矩阵，`true` 表示 1。
pub type Matrix = [[bool; 3]; 3];

/// 把选区图像切成 3 × 3 块，按各块平均亮度与整体均值比较二值化。
///
/// TODO(core): 换成真正的核心算法。
pub fn analyze(frame: &FrameData) -> Matrix {
    let mut matrix = [[false; 3]; 3];
    if frame.width < 3 || frame.height < 3 {
        return matrix;
    }

    let tile_width = (frame.width as f32 / 3.).max(1.);
    let tile_height = (frame.height as f32 / 3.).max(1.);

    let mut luma = [[0f32; 3]; 3];
    for (row, line) in luma.iter_mut().enumerate() {
        for (col, cell) in line.iter_mut().enumerate() {
            let x0 = (col as f32 * tile_width) as u32;
            let y0 = (row as f32 * tile_height) as u32;
            let x1 = (((col + 1) as f32 * tile_width) as u32).min(frame.width);
            let y1 = (((row + 1) as f32 * tile_height) as u32).min(frame.height);
            *cell = average_luma(frame, x0, y0, x1, y1);
        }
    }

    let mean = luma.iter().flatten().sum::<f32>() / 9.;

    for (row, line) in matrix.iter_mut().enumerate() {
        for (col, cell) in line.iter_mut().enumerate() {
            *cell = luma[row][col] >= mean;
        }
    }

    matrix
}

fn average_luma(frame: &FrameData, x0: u32, y0: u32, x1: u32, y1: u32) -> f32 {
    if x1 <= x0 || y1 <= y0 {
        return 0.;
    }

    let mut total = 0f32;
    let mut count = 0u32;
    for y in y0..y1 {
        for x in x0..x1 {
            // 帧是 BGRA8
            let index = ((y * frame.width + x) * 4) as usize;
            let (b, g, r) = (
                frame.bgra[index] as f32,
                frame.bgra[index + 1] as f32,
                frame.bgra[index + 2] as f32,
            );
            total += 0.299 * r + 0.587 * g + 0.114 * b;
            count += 1;
        }
    }

    total / count as f32
}
