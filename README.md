# Tom & Jerry Sense

采集模拟器（MuMu 或其它）画面、自动识别其中 3×3 数字格并输出矩阵的 Windows 小工具。

Rust + [gpui](https://www.gpui.rs/) + [windows-capture](https://crates.io/crates/windows-capture)，识别算法移植自 Python 原型。

## 功能

- 启动后自动挂上 MuMu 模拟器窗口（找不到则退化为整个屏幕），也可手动「选窗口」
- 预览区实时显示采集画面
- 「选定范围」：在预览区拖拽框选。选区按**画面比例**保存，缩放窗口时不会漂移
- 「开始采集」：持续自动识别，识别到立刻停止，并把**识别到的那一帧**定格显示
- 输出 3×3 矩阵（亮 = 1，暗 = 0），同时给出命中格数与置信度
- 纯 GUI，不创建控制台窗口

## 环境要求

- Windows 10 1903 及以上 / Windows 11（依赖 Windows Graphics Capture），x64
- 从源码构建需要 Rust stable 1.100 及以上（edition 2024；gpui 0.3.0 的宏用到 1.100 才稳定的 `str::trim_prefix`）

## 使用

1. 下载 Release 的 zip 并解压。**`tom-and-jerry-sense.exe` 必须和 `assets/templates.bin` 放在一起**（模板库文件，运行时只读它）。
2. 双击 `tom-and-jerry-sense.exe`。
3. 看状态栏是否显示「已连接 · <窗口名>」。不对就点「选窗口」手动选。
4. 点「选定范围」，在预览区按住左键拖出一个框，把 3×3 数字格框进去（四周留一点余量即可）。
5. 点「开始采集」。状态栏显示「查找中」，识别到后自动停止、画面定格、矩阵面板亮起。
6. 查找会一直持续，直到识别到或你手动点「停止」；「清空」清除选区与结果。

## 从源码构建

```powershell
cargo build --release
```

产物是 `target/release/tom-and-jerry-sense.exe`，运行时同级需要有 `assets/templates.bin`。

## 识别算法

框选的矩形只是「搜索区域」，里面可能混着场景，所以不把框三等分，而是：

1. **响应图**：BGRA → Lab，取 b\* 通道做 top-hat，得到与背景颜色无关的「暖色细笔画」响应。
2. **字形候选**：8 连通域 → 面积 / 尺寸 / 长宽比过滤 → 归一化成 16×16 补丁，与模板库做余弦相似度（阈值 0.40），不像数字的丢弃；再用封闭区域数与长宽比做几何判别（闭环是 0，细瘦单笔画是 1）。
3. **晶格拟合**：用候选中心拟合 3×3 晶格，自行决定位置与间距，至少命中 6 格。
4. **补格**：漏掉的格子用「比背景更暗」的响应在预测位置再找一次。

模板库由 `assets/examples` 里标注 `tight: true` 的 5 张图构建：每张按九宫格切 9 个补丁，再做 8 个变体（原图、上下左右平移、模糊、0.6×/1.5× 缩放），共 360 个补丁。这份模板库在开发期算好后存成 `assets/templates.bin`，正式程序启动时直接读它，不解码图片。

## 开发

- 算法回归：`cargo run --release --bin bench`
  拿 `assets/examples/manifest.json` 的 19 张样例校验识别结果，当前基线：整格 18/18、单格 162/162、负样本无误报。
- 重新生成模板库：`cargo run --release --bin bench -- --export`
  改了 `assets/examples` 里的样例后必须重新导出 `assets/templates.bin`，否则正式程序用的还是旧模板。
- 覆盖自动窗口匹配：`SENSE_TARGET=窗口关键字`（例如 `SENSE_TARGET=GridProbe`）。
- 性能：识别跑在独立工作线程，界面线程只派发任务与取回结果；`vision` 的逐像素算子按行用 rayon 并行；release profile 开了 fat LTO、单 codegen unit、strip。

## 目录结构

```
src/main.rs        入口：创建窗口（无系统标题栏）
src/app.rs         应用状态与行为：框选、自动识别、结果定格
src/capture.rs     屏幕采集（WGC）：预览帧 + 最近整帧缓存
src/algorithm.rs   识别门面：加载模板库、把帧交给 grid
src/grid.rs        3×3 数字格识别
src/vision.rs      图像基础算子（Lab、形态学、高斯、连通域、重采样）
src/ui/            界面：标题栏 / 工具条 / 预览 / 矩阵 / 窗口选择
src/bin/bench.rs   开发用算法回归工具（控制台）
assets/templates.bin  预计算模板库（运行时必需）
assets/examples/      模板样例与回归标注（仅开发用）
```

## 已知限制

- 帧率上限约 33 FPS（采集间隔 30 ms），且 WGC 只在窗口内容变化时交付帧，画面静止时没有新帧。
- 模板库来自同一批模拟器截图的 5 张 tight 图；换模拟器、分辨率或 UI 主题后可能需要重新标定样例。
- 只支持 Windows。
