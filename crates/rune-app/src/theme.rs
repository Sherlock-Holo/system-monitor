//! 主题令牌与设计系统配置（唯一事实源：`../../theme.json`）。
//!
//! 直接在编译期内嵌并解析仓库根 `theme.json`，确保颜色、圆角、毛玻璃半径与阴影
//! 令牌随 `theme.json` 自动同步，表现层与视图模块零裸色值或硬编码圆角。

use std::sync::OnceLock;

use rune::{Color, Theme, rune_json};
use rune_kit::{Kit, PopupBackdrop, Radius, SegmentedLook, SegmentedMetrics};

const THEME_JSON: &str = include_str!("../../../theme.json");

/// 红绿灯标题栏三颗圆形控制按钮的固定窗口框架色（对齐 `crates/nsh-csd/src/title_bar.rs`），
/// 独立于 `theme.json` 业务语义色板，仅用于窗口控制按钮及其悬停光晕。
pub fn win_btn_minimize() -> Color {
    Color::srgb_u8(0xf1, 0xbe, 0x3e)
}
pub fn win_btn_maximize() -> Color {
    Color::srgb_u8(0x27, 0xa6, 0x7e)
}
pub fn win_btn_close() -> Color {
    Color::srgb_u8(0xe9, 0x54, 0x58)
}

/// 统一动效与浮层毛玻璃令牌（与 NSH 版 `DESIGN.md` / `MotionTokens` 对齐）。
pub struct BlurTokens;

impl BlurTokens {
    /// 模态背景遮罩模糊半径（pt）。
    pub const SCRIM_SIGMA: f32 = 10.0;

    /// 菜单/子菜单/Tooltip/Toast 等轻量浮层的毛玻璃模糊半径（pt）。
    pub const POPUP_SIGMA: f32 = 18.0;

    /// 轻量浮层背景填充不透明度（让背景模糊透出而不影响可读性）。
    pub const POPUP_FILL_ALPHA: f32 = 0.78;

    /// 浮层阴影透明度相对于 `theme.json` `backdrop` 令牌的缩放比例（由 `backdrop` 统一派生）。
    pub const SHADOW_ALPHA_SCALE: f32 = 0.5;
}

#[derive(Clone, Copy)]
pub struct ThemeFonts {
    pub sans: &'static str,
    pub mono: &'static str,
}

impl ThemeFonts {
    /// 从仓库根 `theme.json`（`cssVars.theme`）一次性读取 `font-sans` 与 `font-mono` 完整字体栈。
    pub fn load() -> Self {
        static FONTS: OnceLock<(String, String)> = OnceLock::new();
        let (sans, mono) = FONTS.get_or_init(|| {
            let parsed = rune_json::parse_owned(THEME_JSON).expect("valid root theme.json");
            let theme_val = parsed.get("cssVars").unwrap_or(&parsed).get("theme");
            let read_stack = |key: &str, fallback: &str| -> String {
                match theme_val.and_then(|t| t.get(key)).and_then(|v| v.as_str()) {
                    Some(s) if !s.trim().is_empty() => s.to_owned(),
                    _ => fallback.to_owned(),
                }
            };
            (
                read_stack("font-sans", "Noto Sans CJK SC, Noto Sans, sans-serif"),
                read_stack("font-mono", "Cascadia Code, JetBrains Mono, monospace"),
            )
        });
        ThemeFonts {
            sans: sans.as_str(),
            mono: mono.as_str(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct ThemePalette {
    pub page: Color,
    pub card: Color,
    pub surface: Color,
    pub popover: Color,
    pub titlebar: Color,
    pub titlebar_border: Color,
    pub titlebar_fg: Color,
    pub titlebar_inactive: Color,
    pub text: Color,
    pub ink_body: Color,
    pub ink_subtle: Color,
    pub muted: Color,
    pub border: Color,
    pub border_strong: Color,
    pub primary: Color,
    pub primary_fg: Color,
    pub accent_bg: Color,
    pub bar_track: Color,
    pub bar_ok: Color,
    pub bar_warn: Color,
    pub bar_high: Color,
    pub chart_mem: Color,
    pub chart_swap: Color,
    pub chart_net_rx: Color,
    pub chart_net_tx: Color,
    pub chart_disk_read: Color,
    pub chart_disk_write: Color,
    pub cpu: [Color; 12],
    pub backdrop: Color,
    pub shadow_color: Color,
    pub radius: f32,
}

impl ThemePalette {
    pub fn for_mode(dark: bool) -> &'static Self {
        static LIGHT: OnceLock<ThemePalette> = OnceLock::new();
        static DARK: OnceLock<ThemePalette> = OnceLock::new();
        if dark {
            DARK.get_or_init(|| Self::load(true))
        } else {
            LIGHT.get_or_init(|| Self::load(false))
        }
    }

    fn load(dark: bool) -> Self {
        let mode_key = if dark { "dark" } else { "light" };
        let parsed = rune_json::parse_owned(THEME_JSON).expect("valid root theme.json");

        let css_vars = parsed.get("cssVars").unwrap_or(&parsed);
        let radius = css_vars
            .get("theme")
            .and_then(|t| t.get("radius"))
            .and_then(|r| r.as_str())
            .and_then(parse_css_length_pt)
            .unwrap_or(8.0);

        let backdrop_raw = css_vars
            .get(mode_key)
            .and_then(|m| m.get("backdrop"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);

        // `Theme::from_value` 支持 `#rgb` / `#rrggbb` / `#rrggbbaa`；`backdrop` 为 CSS `rgba(...)`，
        // 这里先过滤 `rgba(...)` 单独解析再喂给 `Theme::from_value`，保持 `theme.json` 单一事实源。
        let mut sanitized = css_vars.clone();
        if let Some(entries) = sanitized.get_mut(mode_key).and_then(|v| v.as_object_mut()) {
            entries.retain(|(_, v)| {
                v.as_str()
                    .is_none_or(|s| !s.trim_start().starts_with("rgba("))
            });
        }
        let rune_theme = Theme::from_value(&sanitized, dark).expect("parse theme.json via rune");

        let tok = |name: &str| -> Color { rune_theme.color(name) };
        let backdrop = backdrop_raw
            .as_deref()
            .and_then(parse_css_color)
            .unwrap_or_else(|| tok("background"));

        let shadow_color = Color {
            a: (backdrop.a * BlurTokens::SHADOW_ALPHA_SCALE).clamp(0.0, 1.0),
            ..backdrop
        };

        Self {
            page: tok("background"),
            card: tok("card"),
            surface: tok("sidebar"),
            popover: tok("popover"),
            titlebar: tok("titlebar"),
            titlebar_border: tok("titlebar-border"),
            titlebar_fg: tok("titlebar-foreground"),
            titlebar_inactive: tok("titlebar-inactive"),
            text: tok("foreground"),
            ink_body: tok("ink-body"),
            ink_subtle: tok("ink-subtle"),
            muted: tok("muted-foreground"),
            border: tok("border"),
            border_strong: tok("border-strong"),
            primary: tok("primary"),
            primary_fg: tok("primary-foreground"),
            accent_bg: tok("accent"),
            bar_track: tok("bar-track"),
            bar_ok: tok("bar-ok"),
            bar_warn: tok("bar-warn"),
            bar_high: tok("bar-high"),
            chart_mem: tok("chart-mem"),
            chart_swap: tok("chart-swap"),
            chart_net_rx: tok("chart-net-rx"),
            chart_net_tx: tok("chart-net-tx"),
            chart_disk_read: tok("chart-disk-read"),
            chart_disk_write: tok("chart-disk-write"),
            cpu: [
                tok("cpu-0"),
                tok("cpu-1"),
                tok("cpu-2"),
                tok("cpu-3"),
                tok("cpu-4"),
                tok("cpu-5"),
                tok("cpu-6"),
                tok("cpu-7"),
                tok("cpu-8"),
                tok("cpu-9"),
                tok("cpu-10"),
                tok("cpu-11"),
            ],
            backdrop,
            shadow_color,
            radius,
        }
    }

    pub fn cpu_core(&self, idx: usize) -> Color {
        self.cpu[idx % self.cpu.len()]
    }

    pub fn capacity_tone(&self, pct: f64) -> Color {
        if pct >= 90.0 {
            self.bar_high
        } else if pct >= 75.0 {
            self.bar_warn
        } else {
            self.bar_ok
        }
    }

    /// 构造遵循 `theme.json` 色板、圆角与透明降级策略的 `Kit`。
    pub fn build_kit(&self, dark: bool, reduced_transparency: bool) -> Kit {
        let mut k = Kit::neutral(dark);
        k.c.page = self.page;
        k.c.bg_base = self.card;
        k.c.bg_deep = self.surface;
        k.c.layer_01 = self.card;
        k.c.layer_02 = self.surface;
        k.c.layer_03 = self.bar_track;
        k.c.layer_04 = self.border_strong;
        k.c.surface_base = self.card;
        k.c.surface_raised = self.popover;
        k.c.surface_raised_base = self.popover;
        k.c.text_base = self.text;
        k.c.text_strong = self.text;
        k.c.text_muted = self.muted;
        k.c.text_weak = self.ink_body;
        k.c.text_faint = self.ink_subtle;
        k.c.icon_muted = self.muted;
        k.c.icon_weaker = self.ink_subtle;
        k.c.border_base = self.border;
        k.c.border_weak = self.border;
        k.c.border_muted = self.border;
        k.c.border_strong = self.border_strong;
        k.c.hover = self.accent_bg;
        // `rune-kit` 的 `Switch` 开启态轨道、`Slider` 已填充轨道、`Radio` 等主强调控件均读取 `bg_accent`，
        // `ButtonVariant::Submit` / `Contrast` 读取 `bg_icon_button_contrast` / `bg_contrast` 并配对
        // `submit_fg` / `submit_icon` / `text_contrast`。统一绑定至 `primary` / `primary_fg`，
        // 避免误用悬停浅底色 `accent` 或与 `Kit::neutral` 默认 `t.text` 跨来源耦合。
        let (submit_highlight, state_hover, state_pressed) = if dark {
            (
                k.c.white.alpha(0.2),
                k.c.white.alpha(0.12),
                k.c.white.alpha(0.2),
            )
        } else {
            (
                Color::TRANSPARENT,
                k.c.black.alpha(0.08),
                k.c.black.alpha(0.16),
            )
        };
        k.c.bg_accent = self.primary;
        k.c.bg_contrast = self.primary;
        k.c.bg_icon_button_contrast = self.primary;
        k.c.submit_highlight = submit_highlight;
        k.c.submit_hover = state_hover;
        k.c.contrast_hover = state_hover;
        k.c.contrast_pressed = state_pressed;
        k.c.submit_fg = self.primary_fg;
        k.c.submit_icon = self.primary_fg;
        k.c.text_contrast = self.primary_fg;
        k.c.knob_on = self.primary_fg;
        k.c.text_accent = self.primary;
        k.c.icon_accent = self.primary;
        k.c.border_focus = self.primary;
        k.c.success.icon = self.chart_swap;
        k.c.warning.icon = self.bar_warn;
        k.c.danger.icon = self.bar_high;
        k.c.danger.fg = self.bar_high;
        k.c.info.icon = self.bar_ok;
        k.c.scrim = self.backdrop;

        let r = self.radius;
        k.radius = Radius {
            xs: (r * 0.5).max(2.0),
            sm: (r * 0.75).max(4.0),
            md: r,
            lg: r,
            xl: (r * 1.5).max(r),
        };

        // 为 Menu / 子菜单等弹出浮层统一开启毛玻璃；系统开启「减少透明度」时退化为不透明表面。
        if !reduced_transparency {
            k.metrics.popup_backdrop = Some(PopupBackdrop::frosted(
                BlurTokens::POPUP_SIGMA,
                BlurTokens::POPUP_FILL_ALPHA,
            ));
        }

        k
    }

    /// 克隆专供 `Menu` / 右键菜单使用的局部 `Kit`，对齐 NSH 弹出菜单间距、边框、图标/快捷键色与前导主色勾选。
    pub fn menu_kit(&self, base: &Kit) -> Kit {
        let mut mk = base.clone();
        // `rune-kit` 菜单图标读取 `c.icon_base`、快捷键提示读取 `c.text_faint`；
        // 统一对齐 `muted`（与 NSH 菜单的 `Palette::ink_muted` 一致）。
        mk.c.icon_base = self.muted;
        mk.c.text_faint = self.muted;
        mk.metrics.menu = Some(rune_kit::MenuMetrics {
            padding: 4.0,
            separator_above: 4.0,
            separator_below: 4.0,
            border_width: 1.0,
            border_color: Some(self.border),
            check_placement: rune_kit::MenuCheckPlacement::Leading,
            check_color: Some(self.primary),
            ..rune_kit::MenuMetrics::kit(&mk)
        });
        mk.metrics.popup_row = Some(rune_kit::PopupRowMetrics {
            height: 30.0,
            radius: base.radius.sm,
            selected_fill: None,
        });
        mk
    }

    /// 克隆专供 `SegmentedControl` 使用的局部 `Kit`，避免修改全局 `k.ty.ui` 影响其他控件正文。
    pub fn segmented_kit(&self, base: &Kit) -> Kit {
        let mut k = base.clone();
        k.ty.ui.weight = 500.0;
        k.metrics.segmented = Some(SegmentedMetrics {
            height: 34.0,
            padding_x: 12.0,
            radius: self.radius,
            inset: 4.0,
            gap: 4.0,
        });
        k.metrics.segmented_look = Some(SegmentedLook {
            track_fill: self.surface,
            track_border_width: 1.0,
            track_border_color: self.border,
            indicator_fill: self.card,
            indicator_border_width: 1.0,
            indicator_border_color: self.border_strong,
            indicator_elevated: true,
            hover_fill: self.accent_bg,
            active_ink: self.text,
            inactive_ink: self.muted,
            flat: true,
        });
        k
    }

    /// 为 Toast / Tooltip 等轻量浮层应用统一的背景模糊与半透明表面（遵循减少透明度退化）。
    pub fn apply_frosted_overlay(&self, e: rune::El, reduced_transparency: bool) -> rune::El {
        if reduced_transparency {
            e.fill(self.popover)
        } else {
            e.backdrop_blur(BlurTokens::POPUP_SIGMA).fill(Color {
                a: BlurTokens::POPUP_FILL_ALPHA,
                ..self.popover
            })
        }
    }
}

fn parse_css_length_pt(s: &str) -> Option<f32> {
    let trimmed = s.trim();
    if let Some(rem) = trimmed.strip_suffix("rem") {
        rem.trim().parse::<f32>().ok().map(|v| v * 16.0)
    } else if let Some(px) = trimmed.strip_suffix("px") {
        px.trim().parse::<f32>().ok()
    } else {
        trimmed.parse::<f32>().ok()
    }
}

fn parse_css_color(s: &str) -> Option<Color> {
    let trimmed = s.trim();
    if let Some(hex_col) = rune::hex(trimmed) {
        return Some(hex_col);
    }
    let inner = trimmed.strip_prefix("rgba(")?.strip_suffix(')')?;
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return None;
    }
    let r = parts[0].parse::<u8>().ok()?;
    let g = parts[1].parse::<u8>().ok()?;
    let b = parts[2].parse::<u8>().ok()?;
    let a = parts[3].parse::<f32>().ok()?.clamp(0.0, 1.0);
    let base = Color::srgb_u8(r, g, b);
    Some(Color { a, ..base })
}
