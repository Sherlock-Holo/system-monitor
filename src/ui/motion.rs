//! 全应用动效令牌、原生过渡/运动构造、图表动画规格与减弱动态效果辅助。

use nsh_base::plot::PlotMotion;
use nsh_core::prelude::*;
use nsh_core::{LayoutAnimation, LayoutCurve, LayoutTransition};

/// 全应用统一动效令牌。
pub struct MotionTokens;

impl MotionTokens {
    /// 悬停底色、边框与微状态切换（120ms）。
    pub const INSTANT_MS: f32 = 120.0;

    /// 按压缩放、开关滑块、小型面板入场（180ms）。
    pub const FAST_MS: f32 = 180.0;

    /// 弹窗、页面淡入、布局变化（240ms）。
    pub const BASE_MS: f32 = 240.0;

    /// 资源图表首次展开时长（420ms）。
    pub const PLOT_APPEAR_MS: f32 = 420.0;

    /// 按钮按压缩放比例。
    pub const PRESS_SCALE: f32 = 0.97;

    /// 图标按钮按压缩放比例。
    pub const ICON_PRESS_SCALE: f32 = 0.95;

    /// 内容入场起始缩放比例。
    pub const ENTER_SCALE: f32 = 0.97;

    /// 搜索条、轻量横幅微入场距离（4pt）。
    pub const DISTANCE_XS: f32 = 4.0;

    /// 弹窗上浮入场距离（10pt）。
    pub const DIALOG_RISE: f32 = 10.0;

    /// 启用减弱动态效果时将时长归零。
    pub fn duration_ms(ms: f32) -> f32 {
        if reduce_motion() { 0.0 } else { ms }
    }

    /// 按钮按压反馈（悬停与按压缩放 + soft-settle 缓动），自动响应 `reduce_motion()`。
    pub fn interactive_feedback(
        el: nsh_base::ButtonElement,
        press_scale: f32,
    ) -> nsh_base::ButtonElement {
        el.transition_all()
            .duration(move || Self::duration_ms(Self::FAST_MS))
            .ease_bezier(0.22, 1.0, 0.36, 1.0)
            .active(move |s| {
                if reduce_motion() {
                    s.opacity(0.88)
                } else {
                    s.scale(press_scale).opacity(0.92)
                }
            })
    }

    /// 行或菜单项颜色过渡（120ms ease-out）。
    pub fn row_transition<E: Styled>(el: E) -> E {
        el.transition_colors()
            .duration(move || Self::duration_ms(Self::INSTANT_MS))
            .ease_out()
    }

    /// 只对用户交互触发的布局展开/收起执行原生布局动画。
    pub fn layout_update<R>(update: impl FnOnce() -> R) -> R {
        if !reduce_motion() {
            let transition = LayoutTransition::new(LayoutCurve::EaseInEaseOut, Self::BASE_MS);
            animate_layout(LayoutAnimation::all(transition));
        }

        update()
    }

    /// 轻微上浮并放大的入场规格。
    pub fn entering(distance: f32) -> Motion {
        let timing = KeyframeTiming::new(Self::duration_ms(Self::FAST_MS)).easing(Easing::EaseOut);
        let spec = if reduce_motion() {
            MotionSpec::new(timing).values(MotionChannel::Opacity, [1.0, 1.0])
        } else {
            MotionSpec::new(timing)
                .values(MotionChannel::Opacity, [0.0, 1.0])
                .values(MotionChannel::TranslateY, [distance, 0.0])
                .values(MotionChannel::Scale, [Self::ENTER_SCALE, 1.0])
        };

        motion().entering(spec)
    }

    /// 主页面切换仅淡入，不产生整体滑动位移。
    pub fn fading_in() -> Motion {
        let timing = KeyframeTiming::new(Self::duration_ms(Self::BASE_MS)).easing(Easing::EaseOut);
        let spec = if reduce_motion() {
            MotionSpec::new(timing).values(MotionChannel::Opacity, [1.0, 1.0])
        } else {
            MotionSpec::new(timing).values(MotionChannel::Opacity, [0.0, 1.0])
        };

        motion().entering(spec)
    }

    /// 模态弹窗内容入场：上浮并恢复原尺寸，透明度交由原生 Modal Fade。
    pub fn dialog_entering() -> Motion {
        let timing = KeyframeTiming::new(Self::duration_ms(Self::BASE_MS)).easing(Easing::EaseOut);
        let spec = if reduce_motion() {
            MotionSpec::new(timing).values(MotionChannel::Opacity, [1.0, 1.0])
        } else {
            MotionSpec::new(timing)
                .values(MotionChannel::TranslateY, [Self::DIALOG_RISE, 0.0])
                .values(MotionChannel::Scale, [Self::ENTER_SCALE, 1.0])
        };

        motion().entering(spec)
    }

    /// 折线/面积时序图动效：平滑匀速平移时长（留 2% 余量避免连续重设触发精度漂移）。
    pub fn scroll_timing_ms(interval_secs: f64) -> Option<Timing> {
        if reduce_motion() {
            return None;
        }

        let scroll_ms = (interval_secs.clamp(0.25, 10.0) * 980.0) as f32;

        Some(Timing::new(scroll_ms, Easing::Linear))
    }

    /// 迷你环形仪表盘动效：仅保留首次展开（避免数值微变导致每秒重绘切片画布）。
    pub fn gauge_plot() -> PlotMotion {
        if reduce_motion() {
            return PlotMotion::default();
        }

        PlotMotion {
            appear: Some(Timing::new(Self::PLOT_APPEAR_MS, Easing::EaseOut)),
            ..PlotMotion::default()
        }
    }
}
