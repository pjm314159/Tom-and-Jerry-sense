//! 图像基础操作，语义对齐 OpenCV（Lab 转换、形态学、高斯模糊、连通域、重采样）。
//!
//! 这些函数只服务于 `grid` 里的识别算法，所以刻意保持"够用且与参考实现一致"，
//! 没有做成通用图像库。

/// 单通道 f32 平面。
#[derive(Clone)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
}

impl Plane {
    pub fn zeros(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            data: vec![0.; width * height],
        }
    }

    pub fn new(width: usize, height: usize, data: Vec<f32>) -> Self {
        debug_assert_eq!(data.len(), width * height);
        Self {
            width,
            height,
            data,
        }
    }

    #[inline]
    pub fn at(&self, x: usize, y: usize) -> f32 {
        self.data[y * self.width + x]
    }

    pub fn bounds(&self) -> Vec<f32> {
        self.data.clone()
    }
}

/// 二值掩膜。
#[derive(Clone)]
pub struct Mask {
    pub width: usize,
    pub height: usize,
    pub data: Vec<bool>,
}

impl Mask {
    pub fn new(width: usize, height: usize, data: Vec<bool>) -> Self {
        debug_assert_eq!(data.len(), width * height);
        Self {
            width,
            height,
            data,
        }
    }

    #[inline]
    pub fn at(&self, x: usize, y: usize) -> bool {
        self.data[y * self.width + x]
    }

    pub fn set(&mut self, x: usize, y: usize, value: bool) {
        self.data[y * self.width + x] = value;
    }
}

/// 连通域统计（对齐 `connectedComponentsWithStats`）。
pub struct Component {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    pub area: usize,
    pub centroid_x: f32,
    pub centroid_y: f32,
}

/// BGRA 像素 → cv2 语义的 Lab 的 L 与 b 通道（8bit 量化后的 f32）。
pub fn lab_l_b(bgra: &[u8], width: usize, height: usize) -> (Plane, Plane) {
    let mut lightness = Plane::zeros(width, height);
    let mut warm = Plane::zeros(width, height);

    for index in 0..width * height {
        let offset = index * 4;
        let (b, g, r) = (
            bgra[offset] as f32 / 255.,
            bgra[offset + 1] as f32 / 255.,
            bgra[offset + 2] as f32 / 255.,
        );
        let (l, b_star) = srgb_to_lab(r, g, b);
        lightness.data[index] = quantise_u8(l * 255. / 100.);
        warm.data[index] = quantise_u8(b_star + 128.);
    }

    (lightness, warm)
}

fn quantise_u8(value: f32) -> f32 {
    value.round().clamp(0., 255.)
}

fn linearise(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_to_lab(r: f32, g: f32, b: f32) -> (f32, f32) {
    let (r, g, b) = (linearise(r), linearise(g), linearise(b));

    let x = 0.412_453 * r + 0.357_580 * g + 0.180_423 * b;
    let y = 0.212_671 * r + 0.715_160 * g + 0.072_169 * b;
    let z = 0.019_334 * r + 0.119_193 * g + 0.950_227 * b;

    let _fx = lab_f(x / 0.950_456);
    let fy = lab_f(y / 1.0);
    let fz = lab_f(z / 1.088_754);

    let l = if y > 0.008_856 {
        116. * fy - 16.
    } else {
        903.3 * y
    };

    (l, 200. * (fy - fz))
}

fn lab_f(value: f32) -> f32 {
    if value > 0.008_856 {
        value.cbrt()
    } else {
        7.787 * value + 16. / 116.
    }
}

/// 高斯模糊，ksize 按 OpenCV 规则由 sigma 推导。
pub fn gaussian_blur(src: &Plane, sigma: f64) -> Plane {
    let ksize = ((sigma * 4. * 2. + 1.).round() as usize) | 1;
    gaussian_blur_ksize(src, ksize)
}

/// 高斯模糊，sigma 按 OpenCV 规则由 ksize 推导。
pub fn gaussian_blur_ksize(src: &Plane, ksize: usize) -> Plane {
    let ksize = ksize.max(1) | 1;
    let sigma = 0.3 * ((ksize as f64 - 1.) * 0.5 - 1.) + 0.8;
    let kernel = gaussian_kernel(ksize, sigma);
    let half = (ksize / 2) as isize;

    let mut horizontal = Plane::zeros(src.width, src.height);
    for y in 0..src.height {
        for x in 0..src.width {
            let mut sum = 0.;
            for (index, weight) in kernel.iter().enumerate() {
                let sx = reflect101(x as isize + index as isize - half, src.width as isize);
                sum += src.at(sx, y) * weight;
            }
            horizontal.data[y * src.width + x] = sum;
        }
    }

    let mut out = Plane::zeros(src.width, src.height);
    for y in 0..src.height {
        for x in 0..src.width {
            let mut sum = 0.;
            for (index, weight) in kernel.iter().enumerate() {
                let sy = reflect101(y as isize + index as isize - half, src.height as isize);
                sum += horizontal.at(x, sy) * weight;
            }
            out.data[y * src.width + x] = sum;
        }
    }

    out
}

fn gaussian_kernel(ksize: usize, sigma: f64) -> Vec<f32> {
    let half = (ksize / 2) as f64;
    let mut kernel: Vec<f32> = (0..ksize)
        .map(|index| {
            let x = index as f64 - half;
            (-(x * x) / (2. * sigma * sigma)).exp() as f32
        })
        .collect();
    let sum: f32 = kernel.iter().sum();
    if sum > 0. {
        for value in kernel.iter_mut() {
            *value /= sum;
        }
    }
    kernel
}

fn reflect101(index: isize, length: isize) -> usize {
    if length <= 1 {
        return 0;
    }
    let period = 2 * (length - 1);
    let mut index = index % period;
    if index < 0 {
        index += period;
    }
    if index >= length {
        index = period - index;
    }
    index as usize
}

/// 形态学开运算（先腐蚀后膨胀），窗口为 ksize × ksize 全 1，越界忽略。
pub fn open(src: &Plane, ksize: usize) -> Plane {
    dilate_plane(&erode_plane(src, ksize), ksize)
}

/// 形态学闭运算。
pub fn close_mask(mask: &Mask, ksize: usize) -> Mask {
    erode_mask(&dilate_mask(mask, ksize), ksize)
}

pub fn erode_plane(src: &Plane, ksize: usize) -> Plane {
    morph_plane(src, ksize, true)
}

pub fn dilate_plane(src: &Plane, ksize: usize) -> Plane {
    morph_plane(src, ksize, false)
}

fn morph_plane(src: &Plane, ksize: usize, erode: bool) -> Plane {
    let half = (ksize / 2) as isize;
    let mut out = Plane::zeros(src.width, src.height);
    for y in 0..src.height as isize {
        for x in 0..src.width as isize {
            let mut value = if erode { f32::MAX } else { f32::MIN };
            for dy in -half..=half {
                let sy = y + dy;
                if sy < 0 || sy >= src.height as isize {
                    continue;
                }
                for dx in -half..=half {
                    let sx = x + dx;
                    if sx < 0 || sx >= src.width as isize {
                        continue;
                    }
                    let sample = src.at(sx as usize, sy as usize);
                    value = if erode {
                        value.min(sample)
                    } else {
                        value.max(sample)
                    };
                }
            }
            if value == f32::MAX || value == f32::MIN {
                value = src.at(x as usize, y as usize);
            }
            out.data[y as usize * src.width + x as usize] = value;
        }
    }
    out
}

fn erode_mask(mask: &Mask, ksize: usize) -> Mask {
    morph_mask(mask, ksize, true)
}

fn dilate_mask(mask: &Mask, ksize: usize) -> Mask {
    morph_mask(mask, ksize, false)
}

fn morph_mask(mask: &Mask, ksize: usize, erode: bool) -> Mask {
    let half = (ksize / 2) as isize;
    let mut data = vec![false; mask.width * mask.height];
    for y in 0..mask.height as isize {
        for x in 0..mask.width as isize {
            let mut value = erode;
            for dy in -half..=half {
                let sy = y + dy;
                if sy < 0 || sy >= mask.height as isize {
                    continue;
                }
                for dx in -half..=half {
                    let sx = x + dx;
                    if sx < 0 || sx >= mask.width as isize {
                        continue;
                    }
                    let sample = mask.at(sx as usize, sy as usize);
                    value = if erode {
                        value && sample
                    } else {
                        value || sample
                    };
                }
            }
            data[y as usize * mask.width + x as usize] = value;
        }
    }
    Mask::new(mask.width, mask.height, data)
}

/// 阈值化为掩膜：严格大于。
pub fn greater(src: &Plane, threshold: f32) -> Mask {
    Mask::new(
        src.width,
        src.height,
        src.data.iter().map(|value| *value > threshold).collect(),
    )
}

/// 8 连通前景标记。
pub fn components(mask: &Mask) -> Vec<Component> {
    let mut visited = vec![false; mask.width * mask.height];
    let mut result = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();

    for y in 0..mask.height {
        for x in 0..mask.width {
            let start = y * mask.width + x;
            if visited[start] || !mask.data[start] {
                continue;
            }

            visited[start] = true;
            stack.push((x, y));

            let (mut min_x, mut min_y, mut max_x, mut max_y) = (x, y, x, y);
            let mut area = 0usize;
            let (mut sum_x, mut sum_y) = (0usize, 0usize);

            while let Some((cx, cy)) = stack.pop() {
                area += 1;
                sum_x += cx;
                sum_y += cy;
                min_x = min_x.min(cx);
                max_x = max_x.max(cx);
                min_y = min_y.min(cy);
                max_y = max_y.max(cy);

                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = cx as i32 + dx;
                        let ny = cy as i32 + dy;
                        if nx < 0 || ny < 0 || nx >= mask.width as i32 || ny >= mask.height as i32 {
                            continue;
                        }
                        let index = ny as usize * mask.width + nx as usize;
                        if visited[index] || !mask.data[index] {
                            continue;
                        }
                        visited[index] = true;
                        stack.push((nx as usize, ny as usize));
                    }
                }
            }

            result.push(Component {
                x: min_x,
                y: min_y,
                width: max_x - min_x + 1,
                height: max_y - min_y + 1,
                area,
                centroid_x: sum_x as f32 / area as f32,
                centroid_y: sum_y as f32 / area as f32,
            });
        }
    }

    result
}

/// 统计掩膜中封闭区域的个数（对齐 `findContours(RETR_CCOMP)` 的子轮廓数量）。
pub fn count_holes(mask: &Mask) -> usize {
    let (width, height) = (mask.width, mask.height);
    if width < 3 || height < 3 {
        return 0;
    }

    let mut visited = vec![false; width * height];
    let mut stack: Vec<usize> = Vec::new();

    let push = |index: usize, visited: &mut Vec<bool>, stack: &mut Vec<usize>| {
        if !mask.data[index] && !visited[index] {
            visited[index] = true;
            stack.push(index);
        }
    };

    for x in 0..width {
        push(x, &mut visited, &mut stack);
        push((height - 1) * width + x, &mut visited, &mut stack);
    }
    for y in 0..height {
        push(y * width, &mut visited, &mut stack);
        push(y * width + width - 1, &mut visited, &mut stack);
    }

    // 背景 4 连通洪泛
    while let Some(index) = stack.pop() {
        let (x, y) = (index % width, index / width);
        for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
            let nx = x as i32 + dx;
            let ny = y as i32 + dy;
            if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                continue;
            }
            let neighbour = ny as usize * width + nx as usize;
            if !mask.data[neighbour] && !visited[neighbour] {
                visited[neighbour] = true;
                stack.push(neighbour);
            }
        }
    }

    let mut holes = 0;
    for index in 0..width * height {
        if mask.data[index] || visited[index] {
            continue;
        }
        holes += 1;
        visited[index] = true;
        stack.push(index);
        while let Some(current) = stack.pop() {
            let (x, y) = (current % width, current / width);
            for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                let nx = x as i32 + dx;
                let ny = y as i32 + dy;
                if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                    continue;
                }
                let neighbour = ny as usize * width + nx as usize;
                if !mask.data[neighbour] && !visited[neighbour] {
                    visited[neighbour] = true;
                    stack.push(neighbour);
                }
            }
        }
    }

    holes
}

/// 百分位（线性插值，对齐 `np.percentile`）。
pub fn percentile(values: &[f32], q: f64) -> f32 {
    if values.is_empty() {
        return 0.;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let position = (q / 100.) * (sorted.len() - 1) as f64;
    let low = position.floor() as usize;
    let high = position.ceil() as usize;
    if low == high {
        return sorted[low];
    }
    let weight = (position - low as f64) as f32;
    sorted[low] * (1. - weight) + sorted[high] * weight
}

pub fn median(values: &[f32]) -> f32 {
    percentile(values, 50.)
}

/// 区域平均缩放（对齐 `INTER_AREA`）。
pub fn resize_area(src: &Plane, dst_width: usize, dst_height: usize) -> Plane {
    let mut out = Plane::zeros(dst_width, dst_height);
    let scale_x = src.width as f64 / dst_width as f64;
    let scale_y = src.height as f64 / dst_height as f64;

    for dy in 0..dst_height {
        let y0 = dy as f64 * scale_y;
        let y1 = (dy + 1) as f64 * scale_y;
        for dx in 0..dst_width {
            let x0 = dx as f64 * scale_x;
            let x1 = (dx + 1) as f64 * scale_x;

            let mut total = 0f64;
            let mut weight_sum = 0f64;
            for sy in y0.floor() as usize..(y1.ceil() as usize).min(src.height) {
                let wy = (y1.min(sy as f64 + 1.) - y0.max(sy as f64)).max(0.);
                if wy == 0. {
                    continue;
                }
                for sx in x0.floor() as usize..(x1.ceil() as usize).min(src.width) {
                    let wx = (x1.min(sx as f64 + 1.) - x0.max(sx as f64)).max(0.);
                    if wx == 0. {
                        continue;
                    }
                    total += src.at(sx, sy) as f64 * wx * wy;
                    weight_sum += wx * wy;
                }
            }

            out.data[dy * dst_width + dx] = if weight_sum > 0. {
                (total / weight_sum) as f32
            } else {
                0.
            };
        }
    }

    out
}

/// 双线性缩放（对齐 `INTER_LINEAR`）。
pub fn resize_linear(src: &Plane, dst_width: usize, dst_height: usize) -> Plane {
    let mut out = Plane::zeros(dst_width, dst_height);
    let scale_x = src.width as f64 / dst_width as f64;
    let scale_y = src.height as f64 / dst_height as f64;

    for dy in 0..dst_height {
        let source_y = (dy as f64 + 0.5) * scale_y - 0.5;
        let y0 = source_y.floor().max(0.);
        let y1 = (y0 + 1.).min(src.height as f64 - 1.);
        let wy = (source_y - y0).clamp(0., 1.) as f32;

        for dx in 0..dst_width {
            let source_x = (dx as f64 + 0.5) * scale_x - 0.5;
            let x0 = source_x.floor().max(0.);
            let x1 = (x0 + 1.).min(src.width as f64 - 1.);
            let wx = (source_x - x0).clamp(0., 1.) as f32;

            let top = src.at(x0 as usize, y0 as usize) * (1. - wx)
                + src.at(x1 as usize, y0 as usize) * wx;
            let bottom = src.at(x0 as usize, y1 as usize) * (1. - wx)
                + src.at(x1 as usize, y1 as usize) * wx;

            out.data[dy * dst_width + dx] = top * (1. - wy) + bottom * wy;
        }
    }

    out
}

/// 裁剪子区域。
pub fn crop(src: &Plane, x0: usize, y0: usize, x1: usize, y1: usize) -> Plane {
    let width = x1.saturating_sub(x0);
    let height = y1.saturating_sub(y0);
    let mut out = Plane::zeros(width.max(1), height.max(1));
    for y in 0..height {
        for x in 0..width {
            out.data[y * width + x] = src.at(x0 + x, y0 + y);
        }
    }
    out
}
