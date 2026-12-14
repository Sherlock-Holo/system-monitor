//! 布局量测口径：`on_layout` 量到的 `Bounds` 与写入信号的记录值之间，差多少才算「变了」。
//!
//! NSH 0.9 起文本行高保持精确小数（不再逐标签向上取整到整数像素，`nsh-core` 的 #4717），
//! 而 `Bounds` 仍按设备像素量化：同一行文本在不同 y 偏移下会量出相邻的整数值（例如 15 与 14）。
//!
//! 这个 1pt 抖动本身无害，但资源页各卡片的头部高度、页脚高度都参与 `chart_height()` 的
//! 固定高度预算，图表高度因此跟着 ±1pt 反复切换、每次切换重建画布并重绘——一次折叠被放大成两次绘制。
//!
//! 因此「测量值 → 信号」的写入必须死区化，但死区大小取决于被测量的东西是什么：
//!
//! - **文本行高派生的高度**（卡片头部、各卡片页脚、x 轴页脚）：真实变化以整行行高为单位
//!   （≥12pt），1pt 只可能是量化噪声，用 [`line_height_changed`]。
//! - **连续几何量**（视口宽高、图表区宽度、提示框宽度）：不存在「整行下界」，一个设备像素
//!   就是真实变化，用 [`extent_changed`]——它只吞浮点噪声，绝不吞掉一个像素。
//!
//! 两类**不能共用一个阈值**：1pt 死区放到连续几何上，会在 `pixel_ratio == 1.0`（标准屏）
//! 下把一次真实的 1pt 宽度变化永久吞掉，而 `on_layout` 不会为此再触发，画布与卡片边缘
//! 就此错开一个设备像素并保持到下一次变化。

/// 文本行高派生高度的死区（pt）：小于等于该差值的量测变化视为设备像素量化噪声。
pub const LINE_HEIGHT_DEADBAND_PT: f32 = 1.0;

/// 连续几何量的比较阈值（pt）：仅用于吞掉浮点噪声。
///
/// 必须远小于最小设备像素一步：`pixel_ratio` 2 时是 0.5pt、3 时约 0.33pt，
/// 即使取到 4–5 也仍有 0.25 / 0.2pt。因此真实的一像素变化一定大于它，
/// 而量化 / `.round()` 留下的噪声一定小于它。
pub const EXTENT_EPSILON_PT: f32 = 0.01;

/// 文本行高派生的高度是否真的变了：1pt 以内的差异视为量化噪声。
///
/// 适用于内容高度以整行为单位的视图：卡片头部（标题 13.5pt）、各卡片页脚、x 轴刻度行。
pub fn line_height_changed(prev: f32, next: f32) -> bool {
    (prev - next).abs() > LINE_HEIGHT_DEADBAND_PT
}

/// 连续几何量是否真的变了：一个设备像素就算变化，只忽略浮点噪声。
///
/// 适用于没有行高下界的视图：视口宽高、图表区宽度、提示框宽度。
pub fn extent_changed(prev: f32, next: f32) -> bool {
    (prev - next).abs() > EXTENT_EPSILON_PT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_heights_ignore_one_pixel_quantisation() {
        // 同一行文本在不同 y 偏移下量出相邻整数：不算变化。
        assert!(!line_height_changed(15.0, 14.0));
        assert!(!line_height_changed(14.0, 15.0));
        assert!(!line_height_changed(29.0, 29.0));
        // 恰好 1pt 仍在死区内（本函数的边界）。
        assert!(!line_height_changed(29.0, 30.0));
    }

    #[test]
    fn line_heights_accept_a_whole_line() {
        assert!(line_height_changed(31.0, 39.0));
        assert!(line_height_changed(46.0, 49.0));
        assert!(line_height_changed(0.0, 12.0));
        // 死区外一点点也算变化。
        assert!(line_height_changed(29.0, 30.5));
    }

    #[test]
    fn extents_accept_one_device_pixel() {
        // 标准屏（pixel_ratio 1.0）下 1pt 就是真变化，必须写入信号。
        assert!(extent_changed(1200.0, 1201.0));
        assert!(extent_changed(1201.0, 1200.0));
        // HiDPI 下最小的一步是 0.5pt（ratio 2.0），同样必须写入。
        assert!(extent_changed(1200.0, 1200.5));
        // 1.25 比例下的最小一步。
        assert!(extent_changed(1000.0, 1000.8));
    }

    #[test]
    fn extents_ignore_float_noise_only() {
        assert!(!extent_changed(1200.0, 1200.0));
        assert!(!extent_changed(1200.0, 1200.001));
    }
}
