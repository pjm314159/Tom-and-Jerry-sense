//! 识别算法的门面：加载模板库，把采集帧送进 `grid` 的读取器。

use crate::capture::FrameData;
use crate::grid::{self, GridRead, GridReader, Region};

pub type Matrix = [[bool; 3]; 3];

pub struct Analyser {
    reader: GridReader,
}

impl Analyser {
    /// 读预计算好的模板库（`assets/templates.bin`，由 `bench --export` 生成）。
    pub fn load() -> Result<Self, String> {
        GridReader::from_default_bank().map(|reader| Self { reader })
    }

    pub fn bank_size(&self) -> (usize, usize) {
        self.reader.bank_size()
    }

    /// 在一帧图像里找 3×3 数字格。`None` 表示这一帧里没有可识别的格。
    pub fn read(&self, frame: &FrameData) -> Option<GridRead> {
        self.reader.read(
            &frame.bgra,
            frame.width as usize,
            frame.height as usize,
            Region {
                x0: 0,
                y0: 0,
                x1: frame.width as i32,
                y1: frame.height as i32,
            },
            grid::MIN_FILLED,
        )
    }
}

/// 把识别结果转成界面上显示的二值矩阵。
pub fn to_matrix(read: &GridRead) -> Matrix {
    let mut matrix = [[false; 3]; 3];
    for (row, line) in matrix.iter_mut().enumerate() {
        for (col, cell) in line.iter_mut().enumerate() {
            *cell = read.cells[row][col] != 0;
        }
    }
    matrix
}
