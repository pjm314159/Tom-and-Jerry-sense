//! 3×3 数字格识别（移植自原型 `core.py`）。
//!
//! 思路：用户框出的矩形只是"搜索区域"，格里可能混着场景。所以不把框三等分，
//! 而是
//! 1. `response_map` 把区域转成"暖色细笔画"响应（Lab b* 高通），与背景无关；
//! 2. `digit_candidates` 抠出字形大小的连通块，归一化成 16×16 补丁，
//!    与 `examples/` 里的标注补丁库做余弦相似度打分，不像数字的直接丢弃；
//! 3. `fit_lattice` 用候选中心拟合 3×3 晶格（自行决定位置、间距）；
//! 4. 每个格子取最相似的补丁标签，漏掉的格子再用"比背景更暗"的响应补一次。

use std::{
    fs,
    path::{Path, PathBuf},
};

use rayon::prelude::*;
use serde::Deserialize;

use crate::vision::{self, Mask, Plane};

pub const PATCH_SIZE: usize = 16;

const TOPHAT_KERNEL: usize = 5;
const WARM_WEIGHT: f32 = 0.35;
const DARK_SCALE: f64 = 6.0;
const DARK_WEIGHT: f32 = 0.9;

const MIN_BLOB_AREA: usize = 5;
const MIN_BLOB_HEIGHT: usize = 4;
const MIN_CELL_PIXELS: usize = 5;
const MAX_CANDIDATES: usize = 40;

const MIN_CANDIDATE_SIM: f32 = 0.40;
const LATTICE_TOLERANCE: f32 = 0.32;
pub const MIN_FILLED: usize = 6;
const FILLED_SIMILARITY: f32 = 0.5;

/// 一次读取的结果。
pub struct GridRead {
    pub cells: [[u8; 3]; 3],
    pub similarity: [[f32; 3]; 3],
    pub filled: usize,
    pub confidence: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

struct Candidate {
    box_: (usize, usize, usize, usize),
    center: (f32, f32),
    label: u8,
    similarity: f32,
}

struct Lattice {
    cells: [[Option<usize>; 3]; 3],
    origin: (f32, f32),
    step_x: f32,
    step_y: f32,
}

/// 模板库：补丁（已归一化）+ 标签。
pub struct GridReader {
    patches: Vec<Vec<f32>>,
    labels: Vec<u8>,
}

#[derive(Deserialize)]
struct ManifestEntry {
    file: String,
    #[serde(default)]
    cells: Option<Vec<Vec<u8>>>,
    #[serde(default)]
    tight: Option<bool>,
}

/// 模板库文件头：`TJSBANK1` + 补丁数 + 每块长度 + 标签 + f32 数据（小端）。
const BANK_MAGIC: &[u8; 8] = b"TJSBANK1";
const PATCH_LEN: usize = PATCH_SIZE * PATCH_SIZE;

impl GridReader {
    /// 样例目录（仅开发用：`bench` 回归与导出模板库时读取）。
    pub fn default_examples() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/examples")
    }

    /// 运行时用的模板库文件：优先 exe 同级，其次编译期目录。
    pub fn default_bank() -> PathBuf {
        let compiled = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/templates.bin");
        if compiled.is_file() {
            return compiled;
        }

        if let Ok(exe) = std::env::current_exe()
            && let Some(bundled) = exe.parent().map(|root| root.join("assets/templates.bin"))
            && bundled.is_file()
        {
            return bundled;
        }

        compiled
    }

    /// 读预计算好的模板库（正式运行时用，不需要解码图片）。
    pub fn from_default_bank() -> Result<Self, String> {
        let path = Self::default_bank();
        let bytes = fs::read(&path)
            .map_err(|err| format!("读取模板库失败（{}）：{err}", path.display()))?;
        Self::from_bytes(&bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let header = 16;
        if bytes.len() < header || &bytes[..8] != BANK_MAGIC {
            return Err("不是有效的模板库文件".into());
        }

        let count = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        let len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
        if len != PATCH_LEN {
            return Err(format!("模板库补丁尺寸不符：{len} != {PATCH_LEN}"));
        }

        let expected = header + count + count * len * 4;
        if bytes.len() != expected {
            return Err(format!(
                "模板库文件长度不符：{} != {expected}",
                bytes.len()
            ));
        }

        let labels = bytes[header..header + count].to_vec();
        let data = &bytes[header + count..];
        let patches = data
            .chunks_exact(len * 4)
            .map(|patch| {
                let (values, _) = patch.as_chunks::<4>();
                values
                    .iter()
                    .map(|value| f32::from_le_bytes(*value))
                    .collect()
            })
            .collect();

        Ok(Self { patches, labels })
    }

    /// 序列化成模板库文件（`bench --export` 用）。
    pub fn to_bytes(&self) -> Vec<u8> {
        let count = self.patches.len();
        let mut out = Vec::with_capacity(16 + count + count * PATCH_LEN * 4);
        out.extend_from_slice(BANK_MAGIC);
        out.extend_from_slice(&(count as u32).to_le_bytes());
        out.extend_from_slice(&(PATCH_LEN as u32).to_le_bytes());
        out.extend_from_slice(&self.labels);
        for patch in &self.patches {
            debug_assert_eq!(patch.len(), PATCH_LEN);
            for value in patch {
                out.extend_from_slice(&value.to_le_bytes());
            }
        }
        out
    }

    pub fn from_default_examples() -> Result<Self, String> {
        Self::from_examples(Self::default_examples())
    }

    /// 开发用：从 `examples/` 里标注为 tight 的图构建模板库。
    pub fn from_examples(directory: impl AsRef<Path>) -> Result<Self, String> {
        let root = directory.as_ref();
        let manifest = fs::read_to_string(root.join("manifest.json"))
            .map_err(|err| format!("读取 manifest 失败: {err}"))?;
        let entries: Vec<ManifestEntry> =
            serde_json::from_str(&manifest).map_err(|err| format!("解析 manifest 失败: {err}"))?;

        let mut patches: Vec<Vec<f32>> = Vec::new();
        let mut labels: Vec<u8> = Vec::new();

        for entry in entries {
            if entry.tight != Some(true) {
                continue;
            }
            let Some(cells) = entry.cells else {
                continue;
            };
            if cells.len() < 3 {
                continue;
            }

            let path = root.join(&entry.file);
            let Ok(image) = image::open(&path) else {
                continue;
            };
            let rgb = image.to_rgb8();
            let (width, height) = (rgb.width() as usize, rgb.height() as usize);
            let mut bgra = Vec::with_capacity(width * height * 4);
            for pixel in rgb.pixels() {
                bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
            }

            let response = response_map(&bgra, width, height);
            let cell_w = width as f32 / 3.;
            let cell_h = height as f32 / 3.;

            for (row, row_cells) in cells.iter().enumerate().take(3) {
                for (col, label) in row_cells.iter().enumerate().take(3) {
                    let x0 = (col as f32 * cell_w).round() as usize;
                    let y0 = (row as f32 * cell_h).round() as usize;
                    let x1 = ((col + 1) as f32 * cell_w).round() as usize;
                    let y1 = ((row + 1) as f32 * cell_h).round() as usize;
                    let Some(patch) = cell_patch(&response, x0, y0, x1, y1) else {
                        continue;
                    };
                    patches.push(patch);
                    labels.push(*label);
                }
            }
        }

        if patches.is_empty() {
            return Err(format!("{} 里没有可用的训练补丁", root.display()));
        }

        Ok(Self::augment(patches, labels))
    }

    pub fn bank_size(&self) -> (usize, usize) {
        (
            self.labels.len(),
            self.labels.iter().filter(|label| **label == 1).count(),
        )
    }

    /// 模糊 / 平移 / 缩放变体，让模糊或不同 UI 尺度下的数字也能匹配。
    fn augment(patches: Vec<Vec<f32>>, labels: Vec<u8>) -> Self {
        let images: Vec<Plane> = patches
            .iter()
            .map(|patch| Plane::new(PATCH_SIZE, PATCH_SIZE, patch.clone()))
            .collect();
        let count = images.len();

        let mut variants: Vec<Plane> = Vec::new();
        variants.extend(images.iter().cloned());
        for (dy, dx) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
            for image in &images {
                variants.push(shift(image, dy, dx));
            }
        }
        for image in &images {
            variants.push(vision::gaussian_blur_ksize(image, 3));
        }
        for factor in [0.6f32, 1.5] {
            let size = ((PATCH_SIZE as f32 * factor) as usize).max(4);
            for image in &images {
                let small = if factor < 1. {
                    vision::resize_area(image, size, size)
                } else {
                    vision::resize_linear(image, size, size)
                };
                variants.push(vision::resize_area(&small, PATCH_SIZE, PATCH_SIZE));
            }
        }

        let mut bank_patches = Vec::with_capacity(variants.len());
        let mut bank_labels = Vec::with_capacity(variants.len());
        for (index, grid) in variants.iter().enumerate() {
            if let Some(patch) = normalise(grid) {
                bank_patches.push(patch);
                // 变体按 [原图.., 平移.., 模糊.., 缩放..] 顺序排列，标签循环对应
                bank_labels.push(labels[index % count]);
            }
        }

        Self {
            patches: bank_patches,
            labels: bank_labels,
        }
    }

    /// 找出像数字的连通块，并用模板库打分。
    fn digit_candidates(&self, response: &Plane) -> Vec<Candidate> {
        let threshold = (0.45 * vision::percentile(&response.data, 99.)).max(5.);
        let mask = vision::greater(response, threshold);

        // 字形尺寸上限按搜索区域大小取：同一个数字在不同 UI 缩放下像素尺寸不同，
        // 固定像素上限会把大尺寸的字形整片过滤掉
        let max_height = (response.height / 2).max(MIN_BLOB_HEIGHT);
        let max_width = (response.width / 2).max(MIN_BLOB_HEIGHT);

        // 每个连通块独立打分，分给多核；rayon 的 collect 保持原有顺序
        let mut candidates: Vec<Candidate> = vision::components(&mask)
            .par_iter()
            .filter_map(|component| {
                if component.area < MIN_BLOB_AREA {
                    return None;
                }
                if component.height < MIN_BLOB_HEIGHT || component.height > max_height {
                    return None;
                }
                if component.width > max_width {
                    return None;
                }
                let aspect = component.width as f32 / component.height.max(1) as f32;
                if !(0.08..=1.8).contains(&aspect) {
                    return None;
                }

                let (x0, y0) = (component.x, component.y);
                let (x1, y1) = (x0 + component.width, y0 + component.height);
                let window = vision::crop(response, x0, y0, x1, y1);
                let patch = normalise(&window)?;

                let mut best = 0usize;
                let mut similarity = f32::MIN;
                for (index, bank) in self.patches.iter().enumerate() {
                    let score: f32 = bank.iter().zip(patch.iter()).map(|(a, b)| a * b).sum();
                    if score > similarity {
                        similarity = score;
                        best = index;
                    }
                }
                if similarity < MIN_CANDIDATE_SIM {
                    return None;
                }

                let holes = count_holes(&window, component.height);
                let mut label = self.labels.get(best).copied().unwrap_or(0);
                // 闭环一定是 0，细瘦单笔画一定是 1：几何明确时以几何为准
                if holes >= 1 {
                    label = 0;
                } else if aspect <= 0.5 {
                    label = 1;
                }

                Some(Candidate {
                    box_: (x0, y0, x1, y1),
                    center: (component.centroid_x, component.centroid_y),
                    label,
                    similarity,
                })
            })
            .collect();

        candidates.sort_by(|a, b| {
            b.similarity
                .partial_cmp(&a.similarity)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        candidates.truncate(MAX_CANDIDATES);
        candidates
    }

    /// 拟合最能解释候选点的 3×3 晶格。
    fn fit_lattice(&self, candidates: &[Candidate], min_filled: usize) -> Option<Lattice> {
        if candidates.len() < min_filled {
            return None;
        }

        let count = candidates.len();
        let mut best_score: Option<f32> = None;
        let mut best_cells: Option<[[Option<usize>; 3]; 3]> = None;
        let mut best_geometry: Option<(f32, f32, f32, f32)> = None;

        for i in 0..count {
            for j in 0..count {
                if i == j {
                    continue;
                }
                let step_x = candidates[j].center.0 - candidates[i].center.0;
                if step_x < 8. {
                    continue;
                }
                if (candidates[j].center.1 - candidates[i].center.1).abs() > 0.35 * step_x {
                    continue;
                }

                for k in 0..count {
                    if k == i || k == j {
                        continue;
                    }
                    let step_y = candidates[k].center.1 - candidates[i].center.1;
                    if step_y < 8. {
                        continue;
                    }
                    if (candidates[k].center.0 - candidates[i].center.0).abs() > 0.4 * step_y {
                        continue;
                    }

                    let mut cells: [[Option<usize>; 3]; 3] = [[None; 3]; 3];
                    let mut filled = 0usize;
                    let mut total_similarity = 0f32;

                    for (index, candidate) in candidates.iter().enumerate() {
                        let col = (candidate.center.0 - candidates[i].center.0) / step_x;
                        let row = (candidate.center.1 - candidates[i].center.1) / step_y;
                        let (col_round, row_round) = (col.round(), row.round());
                        if !(0. ..=2.).contains(&col_round) || !(0. ..=2.).contains(&row_round) {
                            continue;
                        }
                        if (col - col_round).abs() > LATTICE_TOLERANCE {
                            continue;
                        }
                        if (row - row_round).abs() > LATTICE_TOLERANCE {
                            continue;
                        }

                        let (row_index, col_index) = (row_round as usize, col_round as usize);
                        match cells[row_index][col_index] {
                            None => {
                                filled += 1;
                                total_similarity += candidate.similarity;
                                cells[row_index][col_index] = Some(index);
                            }
                            Some(previous) => {
                                if candidate.similarity > candidates[previous].similarity {
                                    total_similarity +=
                                        candidate.similarity - candidates[previous].similarity;
                                    cells[row_index][col_index] = Some(index);
                                }
                            }
                        }
                    }

                    if filled < min_filled {
                        continue;
                    }

                    let score = filled as f32 + total_similarity * 0.5;
                    if best_score.is_none_or(|current| score > current) {
                        best_score = Some(score);
                        best_cells = Some(cells);
                        best_geometry = Some((
                            candidates[i].center.0,
                            candidates[i].center.1,
                            step_x,
                            step_y,
                        ));
                    }
                }
            }
        }

        Some(Lattice {
            cells: best_cells?,
            origin: (best_geometry?.0, best_geometry?.1),
            step_x: best_geometry?.2,
            step_y: best_geometry?.3,
        })
    }

    /// 漏掉的格子：用「比背景更暗」的响应在预测位置再找一次。
    fn fill_missing(
        &self,
        crop_bgra: &[u8],
        width: usize,
        height: usize,
        lattice: &mut Lattice,
        candidates: &mut Vec<Candidate>,
    ) {
        let missing: Vec<(usize, usize)> = (0..3)
            .flat_map(|row| (0..3).map(move |col| (row, col)))
            .filter(|(row, col)| lattice.cells[*row][*col].is_none())
            .collect();
        if missing.is_empty() {
            return;
        }

        let dark = dark_response_map(crop_bgra, width, height);
        for (row, col) in missing {
            let center_x = lattice.origin.0 + col as f32 * lattice.step_x;
            let center_y = lattice.origin.1 + row as f32 * lattice.step_y;

            let x0 = (center_x - 0.35 * lattice.step_x).round().max(0.) as usize;
            let x1 = ((center_x + 0.35 * lattice.step_x).round() as i64).clamp(0, width as i64)
                as usize;
            let y0 = (center_y - 0.4 * lattice.step_y).round().max(0.) as usize;
            let y1 = ((center_y + 0.4 * lattice.step_y).round() as i64).clamp(0, height as i64)
                as usize;
            if x1 <= x0 || y1 <= y0 || x1 - x0 < 4 || y1 - y0 < 4 {
                continue;
            }

            let window = vision::crop(&dark, x0, y0, x1, y1);
            let threshold = (0.5 * vision::percentile(&window.data, 99.)).max(3.5);
            let mask = vision::greater(&window, threshold);

            let mut min_x = usize::MAX;
            let mut max_x = 0usize;
            let mut min_y = usize::MAX;
            let mut max_y = 0usize;
            let mut pixels = 0usize;
            for y in 0..mask.height {
                for x in 0..mask.width {
                    if !mask.at(x, y) {
                        continue;
                    }
                    pixels += 1;
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
            if pixels < 6 {
                continue;
            }

            let blob_w = (max_x - min_x + 1) as f32;
            let blob_h = (max_y - min_y + 1) as f32;
            if blob_h < 0.35 * lattice.step_y || blob_h > 0.95 * lattice.step_y {
                continue;
            }
            // 数字明显比格子窄；这里出现宽块通常是木板阴影穿过窗口
            if blob_w > 0.62 * lattice.step_x {
                continue;
            }
            let aspect = blob_w / blob_h.max(1.);
            if !(0.08..=1.15).contains(&aspect) {
                continue;
            }
            let blob_center_x = x0 as f32 + (min_x as f32 + max_x as f32) / 2.;
            if (blob_center_x - center_x).abs() > 0.3 * lattice.step_x {
                continue;
            }

            let Some(label) = structure_label(&mask, blob_w, blob_h) else {
                continue;
            };

            candidates.push(Candidate {
                box_: (
                    x0 + min_x,
                    y0 + min_y,
                    x0 + min_x + blob_w as usize,
                    y0 + min_y + blob_h as usize,
                ),
                center: (
                    x0 as f32 + min_x as f32 + blob_w / 2.,
                    y0 as f32 + min_y as f32 + blob_h / 2.,
                ),
                label,
                similarity: FILLED_SIMILARITY,
            });
            lattice.cells[row][col] = Some(candidates.len() - 1);
        }
    }

    /// 在 `roi` 里定位并读取 3×3 数字格。
    pub fn read(
        &self,
        bgra: &[u8],
        width: usize,
        height: usize,
        roi: Region,
        min_filled: usize,
    ) -> Option<GridRead> {
        if width < 9 || height < 9 {
            return None;
        }

        let left = roi.x0.clamp(0, width as i32 - 9) as usize;
        let top = roi.y0.clamp(0, height as i32 - 9) as usize;
        let right = roi.x1.clamp(0, width as i32).max(left as i32 + 9) as usize;
        let bottom = roi.y1.clamp(0, height as i32).max(top as i32 + 9) as usize;

        let (crop_w, crop_h) = (right - left, bottom - top);
        let crop_bgra = crop_bgra(bgra, width, left, top, crop_w, crop_h);

        let response = response_map(&crop_bgra, crop_w, crop_h);
        let mut candidates = self.digit_candidates(&response);
        if candidates.is_empty() {
            return None;
        }

        // 九个数字尺寸一致：只保留主尺寸，避免 HUD 图标把晶格拉歪
        let strengths: Vec<f32> = candidates.iter().map(|c| c.similarity).collect();
        let strength_threshold = vision::median(&strengths);
        let heights: Vec<f32> = candidates
            .iter()
            .zip(strengths.iter())
            .filter(|(_, strength)| **strength >= strength_threshold)
            .map(|(candidate, _)| (candidate.box_.3 - candidate.box_.1) as f32)
            .collect();
        let median_height = vision::median(&heights);
        candidates.retain(|candidate| {
            let candidate_height = (candidate.box_.3 - candidate.box_.1) as f32;
            (0.45 * median_height..=2.0 * median_height).contains(&candidate_height)
        });

        let mut lattice = self.fit_lattice(&candidates, min_filled)?;
        self.fill_missing(&crop_bgra, crop_w, crop_h, &mut lattice, &mut candidates);

        let mut cells = [[0u8; 3]; 3];
        let mut similarity = [[0f32; 3]; 3];
        let mut filled = 0usize;
        let mut similarity_sum = 0f32;
        for row in 0..3 {
            for col in 0..3 {
                let Some(index) = lattice.cells[row][col] else {
                    continue;
                };
                let candidate = &candidates[index];
                cells[row][col] = candidate.label;
                similarity[row][col] = candidate.similarity;
                filled += 1;
                similarity_sum += candidate.similarity;
            }
        }

        let mean_similarity = if filled > 0 {
            similarity_sum / filled as f32
        } else {
            0.
        };

        Some(GridRead {
            cells,
            similarity,
            filled,
            confidence: mean_similarity * (filled as f32 / 9.),
        })
    }
}

/// 暖色细笔画响应，与背景颜色无关。
fn response_map(bgra: &[u8], width: usize, height: usize) -> Plane {
    let (_lightness, warm_channel) = vision::lab_l_b(bgra, width, height);
    let opened = vision::open(&warm_channel, TOPHAT_KERNEL);

    let mut data = vec![0f32; width * height];
    data.par_chunks_mut(width)
        .zip(warm_channel.data.par_chunks(width))
        .zip(opened.data.par_chunks(width))
        .for_each(|((out_row, warm_row), opened_row)| {
            for (out, (warm, opened)) in out_row
                .iter_mut()
                .zip(warm_row.iter().zip(opened_row.iter()))
            {
                let tophat = warm - opened;
                *out = tophat + WARM_WEIGHT * (warm - 128.).max(0.);
            }
        });
    Plane::new(width, height, data)
}

/// 「比背景更暗」的响应：亮木板上数字是暗橄榄色描边，暖色滤波看不到。
fn dark_response_map(bgra: &[u8], width: usize, height: usize) -> Plane {
    let (lightness, warm_channel) = vision::lab_l_b(bgra, width, height);
    let background_l = vision::gaussian_blur(&lightness, DARK_SCALE);
    let background_warm = vision::gaussian_blur(&warm_channel, DARK_SCALE);

    let mut data = vec![0f32; width * height];
    data.par_chunks_mut(width)
        .zip(lightness.data.par_chunks(width))
        .zip(warm_channel.data.par_chunks(width))
        .zip(background_l.data.par_chunks(width))
        .zip(background_warm.data.par_chunks(width))
        .for_each(|((((out_row, l_row), warm_row), background_l_row), background_warm_row)| {
            for (out, (((l, warm), background_l), background_warm)) in out_row.iter_mut().zip(
                l_row
                    .iter()
                    .zip(warm_row.iter())
                    .zip(background_l_row.iter())
                    .zip(background_warm_row.iter()),
            ) {
                let dark = (background_l - l).max(0.);
                let warm = (warm - background_warm).max(0.);
                *out = warm + DARK_WEIGHT * dark;
            }
        });
    Plane::new(width, height, data)
}

/// 归一化补丁：缩放到 16×16，去均值、L2 归一化。
fn normalise(patch: &Plane) -> Option<Vec<f32>> {
    if patch.height < 3 || patch.width < 2 {
        return None;
    }

    let resized = vision::resize_area(patch, PATCH_SIZE, PATCH_SIZE);
    let mean = resized.data.iter().sum::<f32>() / resized.data.len() as f32;
    let mut data: Vec<f32> = resized.data.iter().map(|value| value - mean).collect();
    let norm = data.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm < 1e-6 {
        return None;
    }
    for value in data.iter_mut() {
        *value /= norm;
    }
    Some(data)
}

/// 取出格子内部有效笔画的归一化补丁。
fn cell_patch(
    response: &Plane,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
) -> Option<Vec<f32>> {
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let window = vision::crop(
        response,
        x0.min(response.width),
        y0.min(response.height),
        x1.min(response.width),
        y1.min(response.height),
    );
    if window.data.len() < 9 {
        return None;
    }

    let threshold = (0.45 * vision::percentile(&window.data, 99.)).max(5.);
    let mask = vision::greater(&window, threshold);

    let (mut min_x, mut min_y, mut max_x, mut max_y, mut count) =
        (usize::MAX, usize::MAX, 0usize, 0usize, 0usize);
    for y in 0..mask.height {
        for x in 0..mask.width {
            if !mask.at(x, y) {
                continue;
            }
            count += 1;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
    }
    if count < MIN_CELL_PIXELS {
        return None;
    }

    let mark = vision::crop(&window, min_x, min_y, max_x + 1, max_y + 1);
    normalise(&mark)
}

/// 闭合区域数量：空心「0」有一个，单笔画没有。
fn count_holes(window: &Plane, height: usize) -> usize {
    if window.data.is_empty() {
        return 0;
    }
    let threshold = (0.45 * vision::percentile(&window.data, 99.)).max(5.);
    let mask = vision::greater(window, threshold);

    let mut kernel = (0.3 * height as f32).round() as i32 | 1;
    kernel = kernel.clamp(3, 11);
    let closed = vision::close_mask(&mask, kernel as usize);
    vision::count_holes(&closed)
}

/// 几何判别：闭环 → 0；细瘦单笔画 → 1；模糊 → None。
fn structure_label(mask: &Mask, width: f32, height: f32) -> Option<u8> {
    let mut kernel = (0.35 * height).round() as i32 | 1;
    kernel = kernel.clamp(3, 13);
    let closed = vision::close_mask(mask, kernel as usize);
    if vision::count_holes(&closed) >= 1 {
        return Some(0);
    }

    let aspect = width / height.max(1.);
    if aspect <= 0.55 {
        return Some(1);
    }
    if aspect >= 0.72 {
        return Some(0);
    }
    None
}

fn shift(src: &Plane, dy: i32, dx: i32) -> Plane {
    let mut out = Plane::zeros(src.width, src.height);
    for y in 0..src.height {
        for x in 0..src.width {
            let sy = (y as i32 + dy).rem_euclid(src.height as i32) as usize;
            let sx = (x as i32 + dx).rem_euclid(src.width as i32) as usize;
            out.data[y * src.width + x] = src.at(sx, sy);
        }
    }
    out
}

fn crop_bgra(
    src: &[u8],
    src_width: usize,
    x0: usize,
    y0: usize,
    width: usize,
    height: usize,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let start = ((y0 + y) * src_width + x0) * 4;
        out.extend_from_slice(&src[start..start + width * 4]);
    }
    out
}
