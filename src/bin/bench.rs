//! 算法回归工具：拿 `assets/examples/manifest.json` 的标注校验识别结果。
//!
//! 用法：`cargo run --release --bin bench`

use std::{fs, path::Path, time::Instant};

use serde::Deserialize;
use tom_and_jerry_sense::grid::{self, GridReader, Region};

#[derive(Deserialize)]
struct Entry {
    file: String,
    #[serde(default)]
    cells: Option<Vec<Vec<u8>>>,
    #[serde(default)]
    tight: Option<bool>,
}

fn main() {
    let root = GridReader::default_examples();
    let started = Instant::now();
    let reader = match GridReader::from_default_examples() {
        Ok(reader) => reader,
        Err(err) => {
            eprintln!("构建模板库失败: {err}");
            std::process::exit(1);
        }
    };
    let (bank, ones) = reader.bank_size();
    println!(
        "模板库: {bank} 个补丁（其中 1 有 {ones} 个），构建耗时 {:?}",
        started.elapsed()
    );

    // `bench --export`：把算好的模板库写成 assets/templates.bin，供正式程序直接读取
    if std::env::args().any(|arg| arg == "--export") {
        let path = root.parent().unwrap_or(&root).join("templates.bin");
        let bytes = reader.to_bytes();
        fs::write(&path, &bytes).unwrap_or_else(|err| {
            eprintln!("写入 {} 失败: {err}", path.display());
            std::process::exit(1);
        });
        println!(
            "已导出 {}（{bank} 个补丁，{} 字节）",
            path.display(),
            bytes.len()
        );
    }

    // 运行时读的就是这份文件，顺便校验它能加载、规模一致
    match GridReader::from_default_bank() {
        Ok(loaded) => {
            let (loaded_bank, loaded_ones) = loaded.bank_size();
            if (loaded_bank, loaded_ones) != (bank, ones) {
                println!("警告: assets/templates.bin 与样例算出的模板库不一致（{loaded_bank}/{loaded_ones}），请重新 --export");
            }
        }
        Err(err) => println!("提示: 还没有可用的 assets/templates.bin（{err}），运行 `bench --export` 生成"),
    }

    let manifest = fs::read_to_string(Path::new(&root).join("manifest.json")).unwrap();
    let entries: Vec<Entry> = serde_json::from_str(&manifest).unwrap();

    let (mut exact, mut compared) = (0usize, 0usize);
    let (mut cell_ok, mut cell_total) = (0usize, 0usize);

    for entry in entries {
        let path = Path::new(&root).join(&entry.file);
        let Ok(image) = image::open(&path) else {
            println!("跳过 {}", entry.file);
            continue;
        };
        let rgb = image.to_rgb8();
        let (width, height) = (rgb.width() as usize, rgb.height() as usize);
        let mut bgra = Vec::with_capacity(width * height * 4);
        for pixel in rgb.pixels() {
            bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
        }

        let began = Instant::now();
        let read = reader.read(
            &bgra,
            width,
            height,
            Region {
                x0: 0,
                y0: 0,
                x1: width as i32,
                y1: height as i32,
            },
            grid::MIN_FILLED,
        );
        let elapsed = began.elapsed();

        match (&entry.cells, &read) {
            (Some(expected), Some(read)) => {
                compared += 1;
                let same = (0..3).all(|row| {
                    (0..3).all(|col| read.cells[row][col] == expected[row][col])
                });
                if same {
                    exact += 1;
                }
                for (row, expected_row) in expected.iter().enumerate().take(3) {
                    for (col, expected_cell) in expected_row.iter().enumerate().take(3) {
                        cell_total += 1;
                        if read.cells[row][col] == *expected_cell {
                            cell_ok += 1;
                        }
                    }
                }
                println!(
                    "{} {}  期望 {:?}  实得 {:?}  filled={} conf={:.2}  {:?}{}",
                    if same { "OK  " } else { "差异" },
                    entry.file,
                    expected,
                    read.cells,
                    read.filled,
                    read.confidence,
                    elapsed,
                    if entry.tight == Some(true) { " (tight)" } else { "" }
                );
            }
            (Some(_), None) => {
                compared += 1;
                cell_total += 9;
                println!("未识别 {}", entry.file);
            }
            (None, Some(read)) => {
                println!(
                    "误报 {}  {:?}  filled={}",
                    entry.file, read.cells, read.filled
                );
            }
            (None, None) => {
                println!("OK    {} （无格，未误报）", entry.file);
            }
        }
    }

    println!();
    println!(
        "整格完全一致 {exact}/{compared}，单格准确率 {cell_ok}/{cell_total} ({:.1}%)",
        cell_ok as f32 / cell_total.max(1) as f32 * 100.
    );
}
