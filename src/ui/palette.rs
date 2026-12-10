//! 语义化主题令牌访问器（全部色值与圆角来自 `theme.json` -> `nsh_base::theme()`）。

use nsh_base::theme;
use nsh_core::prelude::*;

/// 全应用语义色板与圆角访问器。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette;

impl Palette {
    fn token(name: &str) -> AdaptiveColor {
        theme()
            .color(name)
            .unwrap_or_else(|| theme().muted_foreground)
    }

    pub fn radius() -> Points {
        theme().radius
    }

    /// 禁用态淡化强度；按钮、开关、输入框与复选行共用同一强度，避免各处各写一个魔法值。
    pub fn disabled_opacity() -> f32 {
        0.45
    }

    pub fn canvas() -> AdaptiveColor {
        theme().background
    }

    pub fn surface() -> AdaptiveColor {
        theme().sidebar
    }

    pub fn card() -> AdaptiveColor {
        theme().card
    }

    pub fn popover() -> AdaptiveColor {
        theme().popover
    }

    pub fn active_item() -> AdaptiveColor {
        theme().accent
    }

    pub fn muted() -> AdaptiveColor {
        theme().muted
    }

    pub fn border() -> AdaptiveColor {
        theme().border
    }

    pub fn border_strong() -> AdaptiveColor {
        Self::token("border-strong")
    }

    pub fn window_border(focused: bool) -> AdaptiveColor {
        if focused {
            Self::border_strong()
        } else {
            Self::border()
        }
    }

    pub fn input_border() -> AdaptiveColor {
        theme().input
    }

    pub fn ink() -> AdaptiveColor {
        theme().foreground
    }

    pub fn ink_body() -> AdaptiveColor {
        Self::token("ink-body")
    }

    pub fn ink_muted() -> AdaptiveColor {
        theme().muted_foreground
    }

    pub fn ink_subtle() -> AdaptiveColor {
        Self::token("ink-subtle")
    }

    pub fn primary() -> AdaptiveColor {
        theme().primary
    }

    pub fn primary_fg() -> AdaptiveColor {
        theme().primary_foreground
    }

    pub fn ring() -> AdaptiveColor {
        theme().ring
    }

    pub fn danger() -> AdaptiveColor {
        theme().destructive
    }

    pub fn success() -> AdaptiveColor {
        Self::token("success")
    }

    pub fn warning() -> AdaptiveColor {
        Self::token("warning")
    }

    pub fn info() -> AdaptiveColor {
        Self::token("info")
    }

    pub fn backdrop() -> AdaptiveColor {
        Self::token("backdrop")
    }

    pub fn bar_track() -> AdaptiveColor {
        Self::token("bar-track")
    }

    /// 文件系统容量条随占用率切换语义色（<75% 钴蓝，75%-90% 琥珀，>=90% 珊瑚红）。
    pub fn capacity_tone(percent: f64) -> AdaptiveColor {
        if percent >= 90.0 {
            Self::token("bar-high")
        } else if percent >= 75.0 {
            Self::token("bar-warn")
        } else {
            Self::token("bar-ok")
        }
    }

    pub fn chart_mem() -> AdaptiveColor {
        Self::token("chart-mem")
    }

    pub fn chart_swap() -> AdaptiveColor {
        Self::token("chart-swap")
    }

    pub fn chart_net_rx() -> AdaptiveColor {
        Self::token("chart-net-rx")
    }

    pub fn chart_net_tx() -> AdaptiveColor {
        Self::token("chart-net-tx")
    }

    pub fn chart_disk_read() -> AdaptiveColor {
        Self::token("chart-disk-read")
    }

    pub fn chart_disk_write() -> AdaptiveColor {
        Self::token("chart-disk-write")
    }

    /// CPU 核心高辨识循环调色板（`cpu-0` .. `cpu-11`）。
    pub fn cpu_core(index: usize) -> AdaptiveColor {
        let slot = index % 12;

        match slot {
            0 => Self::token("cpu-0"),

            1 => Self::token("cpu-1"),

            2 => Self::token("cpu-2"),

            3 => Self::token("cpu-3"),

            4 => Self::token("cpu-4"),

            5 => Self::token("cpu-5"),

            6 => Self::token("cpu-6"),

            7 => Self::token("cpu-7"),

            8 => Self::token("cpu-8"),

            9 => Self::token("cpu-9"),

            10 => Self::token("cpu-10"),

            _ => Self::token("cpu-11"),
        }
    }

    /// `Input` 光标颜色（`Hsla`）。
    pub fn primary_hsla() -> Hsla {
        color(Self::primary())
    }

    /// `Input` 占位符颜色（`Hsla`）。
    pub fn ink_subtle_hsla() -> Hsla {
        color(Self::ink_subtle())
    }
}
