//! 应用自有的样式化 UI 控件层（封装 `nsh_base` 行为原语、主题令牌、交互状态与动效）。

use std::rc::Rc;

use nsh_base::{
    self, ButtonElement, DataTableAlign, DataTableColumn, DataTableColumnPress, DataTableElement,
    DataTableHeaderCell, DataTableSort, DataTableSortDirection, DataTableStyles, MenuElement,
    MenuEvent, MenuItemElement, MenuSeparatorElement, NumberInputElement, SliderElement,
    SliderValue, SubmenuElement, SwitchElement, TabElement, TabsElement, text_view::PartStyle,
};
use nsh_core::ModalAnimation;
#[cfg(target_os = "linux")]
use nsh_core::desktop::WindowMode;
use nsh_core::element::StyleRefinement;
#[cfg(target_os = "linux")]
use nsh_core::element::desktop;
use nsh_core::prelude::*;
use nsh_core::text_edit;

use super::fonts::Fonts;
use super::icons::IconKind;
use super::metrics;
use super::motion::MotionTokens;
use super::palette::Palette;
use crate::state::SortSpec;
use crate::sys::TableSortKey;

/// 按钮语义变体。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Outline,
    Ghost,
    Danger,
}

impl ButtonVariant {
    fn apply(self, el: ButtonElement) -> ButtonElement {
        match self {
            Self::Primary => el
                .bg(Palette::primary)
                .hover(|s| s.bg(move || Palette::primary().opacity(0.9))),

            Self::Secondary => el
                .bg(Palette::surface)
                .border_1()
                .border_color(Palette::border)
                .hover(|s| s.bg(Palette::active_item)),

            Self::Outline => el
                .bg(Palette::card)
                .border_1()
                .border_color(Palette::border_strong)
                .hover(|s| s.bg(Palette::active_item)),

            Self::Ghost => el.hover(|s| s.bg(Palette::active_item)),

            Self::Danger => el
                .bg(move || Palette::danger().opacity(0.1))
                .border_1()
                .border_color(move || Palette::danger().opacity(0.45))
                .hover(|s| s.bg(move || Palette::danger().opacity(0.18))),
        }
    }

    fn foreground(self) -> AdaptiveColor {
        match self {
            Self::Primary => Palette::primary_fg(),

            Self::Danger => Palette::danger(),

            Self::Secondary | Self::Outline => Palette::ink(),

            Self::Ghost => Palette::ink_muted(),
        }
    }
}

/// 按钮尺寸档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonSize {
    Xs,
    Sm,
    Md,
}

/// 图例色块尺寸档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegendSize {
    Sm,
    Lg,
}

/// 属性键值行数值排版样式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KvValueStyle {
    Plain,
    Tabular,
    Mono,
}

/// 徽标语义色调。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeTone {
    Neutral,
    Primary,
    Success,
    Warning,
    Danger,
}

impl BadgeTone {
    fn bg(self) -> AdaptiveColor {
        match self {
            Self::Neutral => Palette::surface(),

            Self::Primary => Palette::primary().opacity(0.14),

            Self::Success => Palette::success().opacity(0.14),

            Self::Warning => Palette::warning().opacity(0.16),

            Self::Danger => Palette::danger().opacity(0.14),
        }
    }

    fn fg(self) -> AdaptiveColor {
        match self {
            Self::Neutral => Palette::ink_muted(),

            Self::Primary => Palette::primary(),

            Self::Success => Palette::success(),

            Self::Warning => Palette::warning(),

            Self::Danger => Palette::danger(),
        }
    }
}

/// 统一 UI 控件工厂。
pub struct Controls;

impl Controls {
    /// 折叠分组标题栏的实测高度（0.9 下 13.5pt 标题 + `py_1p5` = 29pt）。
    pub const COLLAPSIBLE_HEADER_HEIGHT: f32 = 29.0;

    /// 应用标准文本按钮（含悬停、按压缩放、焦点环与禁用态）。
    pub fn action_button(
        label: impl IntoReactive<SharedString>,
        variant: ButtonVariant,
        size: ButtonSize,
        text_size: Points,
        on_press: impl Fn() + 'static,
    ) -> ButtonElement {
        let base = nsh_base::button()
            .on_press(on_press)
            .flex_shrink_0()
            .flex_row()
            .items_center()
            .justify_center()
            .gap_1p5()
            .rounded(Palette::radius)
            .focus_visible(|s| s.outline(px(2.0)).outline_color(Palette::ring))
            .disabled_style(|s| s.opacity(Palette::disabled_opacity()));

        let sized = match size {
            ButtonSize::Xs => base.px_2().py_0p5(),

            ButtonSize::Sm => base.px_3().py_1(),

            ButtonSize::Md => base.px_4().py_1p5(),
        };

        let styled = variant.apply(sized);

        MotionTokens::interactive_feedback(styled, MotionTokens::PRESS_SCALE).child(
            text(label)
                .whitespace_nowrap()
                .text_size(text_size)
                .font_weight(match variant {
                    ButtonVariant::Primary | ButtonVariant::Danger => FontWeight::SEMIBOLD,

                    _ => FontWeight::MEDIUM,
                })
                .text_color(move || variant.foreground()),
        )
    }

    /// 仅图标按钮（强制提供无障碍名称与悬停提示）。
    pub fn icon_button(
        kind: IconKind,
        accessibility_label: &'static str,
        tooltip_text: &'static str,
        icon_size: Points,
        frame_size: Points,
        variant: ButtonVariant,
        on_press: impl Fn() + 'static,
    ) -> ButtonElement {
        let base = nsh_base::button()
            .accessibility_label(accessibility_label)
            .tooltip(Self::tooltip_card(tooltip_text))
            .flex_shrink_0()
            .size(frame_size)
            .items_center()
            .justify_center()
            .rounded(Palette::radius)
            .focus_visible(|s| s.outline(px(2.0)).outline_color(Palette::ring))
            .disabled_style(|s| s.opacity(Palette::disabled_opacity()))
            .on_press(on_press);

        let styled = variant.apply(base);

        MotionTokens::interactive_feedback(styled, MotionTokens::ICON_PRESS_SCALE)
            .child(kind.render(icon_size, move || variant.foreground()))
    }

    /// 紧凑悬停提示胶囊。
    pub fn tooltip_card(label: &'static str) -> AnyElement {
        view()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(Palette::popover)
            .border_1()
            .border_color(Palette::border)
            .shadow_sm()
            .child(
                text(label)
                    .whitespace_nowrap()
                    .text_size(px(11.5))
                    .text_color(Palette::ink),
            )
            .into_element()
    }

    /// 可切换高亮态的工具栏图标按钮（例如进程搜索开关）。
    pub fn toolbar_icon_toggle(
        kind: IconKind,
        accessibility_label: &'static str,
        tooltip_text: &'static str,
        selected: impl Fn() -> bool + Copy + 'static,
        on_press: impl Fn() + 'static,
    ) -> ButtonElement {
        MotionTokens::interactive_feedback(
            nsh_base::button()
                .accessibility_label(accessibility_label)
                .tooltip(Self::tooltip_card(tooltip_text))
                .selected(selected)
                .on_press(on_press)
                .flex_shrink_0()
                .size(px(30.0))
                .items_center()
                .justify_center()
                .rounded(Palette::radius)
                .border_1()
                .border_color(AdaptiveColor::TRANSPARENT)
                .selected_style(|s| {
                    s.bg(Palette::active_item)
                        .border_color(move || Palette::primary().opacity(0.45))
                })
                .hover(|s| s.bg(Palette::active_item))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(Palette::ring))
                .disabled_style(|s| s.opacity(Palette::disabled_opacity())),
            MotionTokens::ICON_PRESS_SCALE,
        )
        .child(kind.render(px(15.0), move || {
            if selected() {
                Palette::primary()
            } else {
                Palette::ink_muted()
            }
        }))
    }

    /// 工具栏触发按钮（不绑 `on_press`，专供 `Menu::trigger` 接管按压与展开态）。
    pub fn toolbar_trigger(
        kind: IconKind,
        accessibility_label: &'static str,
        tooltip_text: &'static str,
    ) -> ButtonElement {
        MotionTokens::interactive_feedback(
            nsh_base::button()
                .accessibility_label(accessibility_label)
                .tooltip(Self::tooltip_card(tooltip_text))
                .flex_shrink_0()
                .size(px(30.0))
                .items_center()
                .justify_center()
                .rounded(Palette::radius)
                .hover(|s| s.bg(Palette::active_item))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(Palette::ring))
                .disabled_style(|s| s.opacity(Palette::disabled_opacity())),
            MotionTokens::ICON_PRESS_SCALE,
        )
        .child(kind.render(px(15.5), Palette::ink_muted))
    }

    /// 分段导航容器（封装 `nsh_base::tabs`，带原生弹簧指示器）。
    pub fn segmented_tabs(accessibility_label: &'static str) -> TabsElement {
        nsh_base::tabs()
            .accessibility_label(accessibility_label)
            .flex_row()
            .items_center()
            .gap_1()
            .p_1()
            .rounded(Palette::radius)
            .bg(Palette::surface)
            .border_1()
            .border_color(Palette::border)
            .indicator_style(|s| {
                s.top_1()
                    .bottom_1()
                    .rounded_md()
                    .bg(Palette::card)
                    .border_1()
                    .border_color(Palette::border_strong)
                    .shadow_xs()
            })
    }

    /// 分段导航子项（支持前导 SVG 图标或纯文本，带焦点漫游与选中着色）。
    pub fn segmented_tab(
        icon: Option<IconKind>,
        label: impl IntoReactive<SharedString>,
        text_size: Points,
        selected: impl Fn() -> bool + Copy + 'static,
        on_press: impl Fn() + 'static,
    ) -> TabElement {
        let content_color = move || {
            if selected() {
                Palette::primary()
            } else {
                Palette::ink_muted()
            }
        };

        let mut tab = nsh_base::tab()
            .selected(selected)
            .on_press(on_press)
            .flex_row()
            .items_center()
            .justify_center()
            .gap_1p5()
            .px_3()
            .py_1()
            .rounded_md()
            .hover(|s| s.opacity(0.86))
            .active(|s| s.opacity(0.72))
            .transition_colors()
            .duration(move || MotionTokens::duration_ms(MotionTokens::INSTANT_MS))
            .ease_out()
            .focus_visible(|s| s.outline(px(2.0)).outline_color(Palette::ring));

        if let Some(icon_kind) = icon {
            tab = tab.child(icon_kind.render(px(14.0), content_color));
        }

        tab.child(
            text(label)
                .whitespace_nowrap()
                .text_size(text_size)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if selected() {
                        Palette::ink()
                    } else {
                        Palette::ink_muted()
                    }
                }),
        )
    }

    /// 开关控件（封装 `nsh_base::switch`）。
    pub fn toggle_switch(
        label: &'static str,
        checked: impl Fn() -> bool + Copy + 'static,
        on_change: impl Fn(bool) + 'static,
    ) -> SwitchElement {
        nsh_base::switch()
            .accessibility_label(label)
            .checked(checked)
            .on_change(move |next: &bool| on_change(*next))
            .flex_shrink_0()
            .flex_row()
            .items_center()
            .hover(|s| s.opacity(0.92))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(Palette::ring))
            .disabled_style(|s| s.opacity(Palette::disabled_opacity()))
            .track_style(|s| {
                s.w(px(38.0))
                    .h(px(22.0))
                    .p_0p5()
                    .rounded_full()
                    .bg(Palette::border_strong)
                    .checked(|c| c.bg(Palette::primary))
                    .transition_colors()
                    .duration(move || MotionTokens::duration_ms(MotionTokens::FAST_MS))
                    .ease_out()
            })
            .thumb_style(|s| {
                s.size(px(18.0))
                    .rounded_full()
                    .bg(Palette::canvas)
                    .shadow_xs()
                    .checked(|c| c.translate_x(px(16.0)))
                    .transition_transform()
                    .duration(move || MotionTokens::duration_ms(MotionTokens::FAST_MS))
                    .ease_out()
            })
    }

    /// 步进数字输入框（封装 `nsh_base::number_input`）。
    pub fn step_number_input(
        label: &'static str,
        min: f64,
        max: f64,
        step: f64,
        value: impl Fn() -> Option<f64> + 'static,
        on_change: impl Fn(f64) + 'static,
    ) -> NumberInputElement {
        let dec_btn_style = |s: StyleRefinement| {
            s.size(px(28.0))
                .items_center()
                .justify_center()
                .rounded(Palette::radius)
                .bg(Palette::surface)
                .border_1()
                .border_color(Palette::border)
        };

        nsh_base::number_input()
            .accessibility_label(label)
            .min(Some(min))
            .max(Some(max))
            .step(step)
            .value(value)
            .on_change(move |next: &Option<f64>| {
                if let Some(v) = next {
                    on_change(*v);
                }
            })
            .flex_row()
            .items_center()
            .gap_1()
            .decrement_button(IconKind::Minus.render(px(13.0), Palette::ink))
            .increment_button(IconKind::Plus.render(px(13.0), Palette::ink))
            .input_style(|s| {
                let s = s
                    .w(px(64.0))
                    .h(px(28.0))
                    .px_2()
                    .rounded(Palette::radius)
                    .bg(Palette::surface)
                    .border_1()
                    .border_color(Palette::input_border)
                    .text_size(px(13.0))
                    .text_color(Palette::ink)
                    .text_right()
                    .tabular_nums();

                match Fonts::sans_stack() {
                    Some(sans) => s.font_family(sans),

                    None => s,
                }
            })
            .decrement_button_style(dec_btn_style)
            .increment_button_style(dec_btn_style)
    }

    /// 滑块控件（封装 `nsh_base::slider`）。
    pub fn styled_slider(
        label: &'static str,
        min: f64,
        max: f64,
        step: f64,
        value: impl Fn() -> Option<f64> + 'static,
        on_change: impl Fn(f64) + 'static,
    ) -> SliderElement {
        nsh_base::slider()
            .accessibility_label(label)
            .min(min)
            .max(max)
            .step(step)
            .value(move || value().map(SliderValue::Single))
            .on_change(move |val: &SliderValue| {
                on_change(val.end());
            })
            .track_style(|s| s.w(px(150.0)).h(px(22.0)).justify_center())
            .indicator_style(|s| s.h(px(5.0)).rounded_full().bg(Palette::bar_track))
            .range_style(|s| s.h(px(5.0)).rounded_full().bg(Palette::primary))
            .thumb_style(|s| {
                s.size(px(15.0))
                    .rounded_full()
                    .bg(Palette::card)
                    .border_2()
                    .border_color(Palette::primary)
                    .shadow_sm()
                    .transition_all()
                    .duration(move || MotionTokens::duration_ms(MotionTokens::INSTANT_MS))
                    .ease_out()
            })
    }

    /// 统一受控单行文本输入框（内建主题令牌、焦点环与粘贴选区处理）。
    pub fn text_field(
        placeholder: impl Into<String>,
        text_size: Points,
        get_value: impl Fn() -> String + Clone + 'static,
        set_value: impl Fn(String) + Clone + 'static,
    ) -> Input {
        let field_ref = element_ref();
        let selection = stored(None::<Selection>);
        let get_for_paste = get_value.clone();
        let set_for_paste = set_value.clone();

        nsh_base::input()
            .element_ref(&field_ref)
            .px_3()
            .py_1p5()
            .rounded(Palette::radius)
            .bg(Palette::card)
            .border_1()
            .border_color(Palette::input_border)
            .hover(|s| s.border_color(Palette::border_strong))
            .focus(|s| s.border_color(Palette::ring))
            .transition_colors()
            .duration(move || MotionTokens::duration_ms(MotionTokens::INSTANT_MS))
            .ease_out()
            .text_size(text_size)
            .text_color(Palette::ink)
            .placeholder(placeholder.into())
            .placeholder_color(Palette::ink_subtle_hsla)
            .caret_color(Palette::primary_hsla)
            .paste_behavior(PasteBehavior::Report)
            .value(get_value)
            .on_selection_change(move |sel: &Selection| {
                selection.replace(Some(*sel));
            })
            .on_paste(move |paste: &PasteEvent| {
                let inserted = text_edit::pasted(&paste.text, false);
                if inserted.is_empty() {
                    return;
                }

                let mut next = get_for_paste();
                let (a, b) = Self::selection_range(&next, selection.get());
                next.replace_range(a..b, &inserted);
                let caret = text_edit::byte_to_utf16(&next, a + inserted.len()) as u32;
                set_for_paste(next);
                field_ref.set_selection(caret, caret);
            })
            .on_change(move |val: &str| set_value(val.to_owned()))
    }

    fn selection_range(text: &str, sel: Option<Selection>) -> (usize, usize) {
        match sel {
            Some(sel) => {
                let a = text_edit::utf16_to_byte(text, sel.start);
                let b = text_edit::utf16_to_byte(text, sel.end);

                (a.min(b), a.max(b))
            }

            None => (text.len(), text.len()),
        }
    }

    /// 可折叠资源分组（封装 `nsh_base::collapsible().reveal(true)` 原生弹簧展开/收起，
    /// 展开态顶栏与内容体合并为同一张连通卡片，收起态恢复独立圆角胶囊）。
    pub fn collapsible_section(
        title: &'static str,
        open: impl Fn() -> bool + Copy + 'static,
        on_toggle: impl Fn() + 'static,
        header_height: Option<Signal<f32>>,
        summary: impl IntoElement,
        body: impl IntoElement,
    ) -> View {
        let mut header = nsh_base::button()
            .accessibility_label(title)
            .on_press(on_toggle)
            .w_full()
            .flex_shrink_0()
            .flex_row()
            .items_center()
            .justify_between()
            .px_3p5()
            .py_1p5()
            .bg(move || {
                if open() {
                    Palette::surface()
                } else {
                    Palette::card()
                }
            })
            .border_b_1()
            .style_with(move |s| {
                let inner_r = px((Palette::radius().0 - 1.0).max(0.0));

                if open() {
                    s.rounded_t(inner_r).border_b_color(Palette::border())
                } else {
                    s.rounded(inner_r)
                        .border_b_color(AdaptiveColor::TRANSPARENT)
                }
            })
            .hover(|s| s.bg(Palette::active_item))
            .focus_visible(|s| {
                s.outline(px(2.0))
                    .outline_offset(px(-2.0))
                    .outline_color(Palette::ring)
            })
            .transition_colors()
            .duration(move || MotionTokens::duration_ms(MotionTokens::INSTANT_MS))
            .ease_out()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        IconKind::ChevronRight
                            .render(px(15.0), move || {
                                if open() {
                                    Palette::primary()
                                } else {
                                    Palette::ink_muted()
                                }
                            })
                            .rotate(move || deg(if open() { 90.0 } else { 0.0 }))
                            .transition_transform()
                            .duration(move || MotionTokens::duration_ms(MotionTokens::FAST_MS))
                            .ease_out(),
                    )
                    .child(
                        text(title)
                            .role(AccessibilityRole::Header)
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::ink),
                    ),
            )
            .child(summary);

        if let Some(h_sig) = header_height {
            header = header.on_layout(move |b: &Bounds<Points>| {
                let next_h = b.size.height.0.max(0.0);

                // 头部高度参与资源页的图表高度预算，与页脚同一量测口径（见 `metrics`）。
                if metrics::line_height_changed(h_sig.get_untracked(), next_h) {
                    h_sig.set(next_h);
                }
            });
        }

        let collapsible = nsh_base::collapsible()
            .open(open)
            .reveal(move || !reduce_motion())
            .reveal_spring(Some(Spring::new(180.0)))
            .w_full()
            .flex_none()
            .flex_col()
            .child(header)
            .content(body);

        Self::card_surface()
            .w_full()
            .flex_none()
            .flex_col()
            .overflow_hidden()
            .border_color(move || {
                if open() {
                    Palette::primary().opacity(0.35)
                } else {
                    Palette::border()
                }
            })
            .transition_colors()
            .duration(move || MotionTokens::duration_ms(MotionTokens::INSTANT_MS))
            .ease_out()
            .child(collapsible)
    }

    /// 树状表格节点展开/折叠触发按钮（含焦点环、按压反馈与无障碍标签）。
    pub fn tree_toggle_button(expanded: bool, on_press: impl Fn() + 'static) -> ButtonElement {
        MotionTokens::interactive_feedback(
            nsh_base::button()
                .accessibility_label(if expanded {
                    "折叠子进程"
                } else {
                    "展开子进程"
                })
                .size(px(18.0))
                .items_center()
                .justify_center()
                .rounded_xs()
                .hover(|s| s.bg(Palette::active_item))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(Palette::ring))
                .on_press(on_press),
            MotionTokens::ICON_PRESS_SCALE,
        )
        .child(
            IconKind::ChevronRight
                .render(px(12.5), Palette::ink_muted)
                .rotate(deg(if expanded { 90.0 } else { 0.0 })),
        )
    }

    /// 统一模态对话框宿主容器（封装 `nsh_base::dialog` 遮罩、居中卡片与入场动效）。
    pub fn modal_dialog(
        label: impl Fn() -> SharedString + 'static,
        role: impl Fn() -> AccessibilityRole + 'static,
        max_width: impl Fn() -> Points + 'static,
        on_cancel: impl Fn() + 'static,
        body: impl IntoElement,
    ) -> impl IntoElement {
        let card_motion = MotionTokens::dialog_entering();
        let on_cancel = Rc::new(on_cancel);
        let cancel_for_key = on_cancel.clone();
        let cancel_for_modal = on_cancel;

        on_key("escape", move |_| {
            cancel_for_key();
        });

        let mut backdrop = view()
            .test_id("modal-backdrop")
            .flex_1()
            .items_center()
            .justify_center()
            .p_5()
            .bg(Palette::backdrop);

        if let Some(font_sans) = Fonts::sans_stack() {
            backdrop = backdrop.font_family(font_sans);
        }

        #[cfg(target_os = "linux")]
        {
            let window = desktop::current_window();
            let normal_window = computed(move || {
                window
                    .state()
                    .is_none_or(|state| state.mode == WindowMode::Normal)
            });

            // 模态窗口在 `surface.root` 上铺满宿主尺寸，不经过 `AppShell` 的 `overflow_hidden`；
            // 常规态同步内缩 `1pt` 并跟随窗口内圆角裁切，避免遮罩渗出透明圆角或遮挡外描边。
            backdrop = backdrop
                .overflow_hidden()
                .m(move || px(if normal_window.get() { 1.0 } else { 0.0 }))
                .rounded(move || {
                    if normal_window.get() {
                        px((Palette::radius().0 - 1.0).max(0.0))
                    } else {
                        px(0.0)
                    }
                });
        }

        nsh_base::dialog()
            .label(label)
            .close_on_escape(true)
            .animation(move || {
                if reduce_motion() {
                    ModalAnimation::None
                } else {
                    ModalAnimation::Fade
                }
            })
            .role(role)
            .on_cancel(move || cancel_for_modal())
            .child(
                backdrop.child(
                    Self::card_surface()
                        .bind_motion(&card_motion)
                        .w_full()
                        .max_w(max_width)
                        .max_h(px(580.0))
                        .overflow_hidden()
                        .flex_col()
                        .shadow_xl()
                        .child(body),
                ),
            )
    }

    /// 样式化虚拟化数据表格（封装 `nsh_base::data_table`，内部闭环排序绑定、整格表头点击切换与单向指示箭头）。
    pub fn sortable_data_table<K: TableSortKey>(
        accessibility_label: &'static str,
        columns: Memo<Vec<DataTableColumn>>,
        sort_signal: Signal<Option<SortSpec<K>>>,
    ) -> DataTableElement {
        // 自定义表头关闭了 `nsh_base` 内置 `sort_button`（20pt），需通过 `fit_padding`
        // 补足表头左右内边距（20pt）+ 单向箭头（13pt）+ 间距（4pt）+ 呼吸余量（3pt），
        // 防止双击列分割线自适应列宽时截断表头文字或挤占排序箭头。
        const HEADER_FIT_PADDING: f32 = 40.0;

        let table_columns = computed(move || {
            columns.with(|cols| {
                cols.iter()
                    .cloned()
                    .map(|mut col| {
                        col.sortable = false;

                        let min_pad = px(HEADER_FIT_PADDING);
                        col.fit_padding = Some(match col.fit_padding {
                            Some(existing) if existing > min_pad => existing,

                            _ => min_pad,
                        });

                        col
                    })
                    .collect::<Vec<_>>()
            })
        });

        let sort_prop = computed(move || {
            sort_signal.get().map(|s| {
                let mut sort = DataTableSort::default();
                sort.key = SharedString::from(s.key.as_key());
                sort.direction = if s.ascending {
                    DataTableSortDirection::Ascending
                } else {
                    DataTableSortDirection::Descending
                };

                sort
            })
        });

        let mut styles = DataTableStyles::default();
        styles.root = Some(PartStyle(
            StyleRefinement::default()
                .rounded(Palette::radius)
                .border_1()
                .border_color(Palette::border)
                .bg(Palette::card)
                .overflow_hidden()
                .into(),
        ));
        styles.header = Some(PartStyle(
            StyleRefinement::default()
                .bg(Palette::surface)
                .border_b_1()
                .border_color(Palette::border)
                .into(),
        ));
        styles.header_cell = Some(PartStyle(
            StyleRefinement::default()
                .items_stretch()
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(Palette::ink_muted)
                .into(),
        ));
        styles.header_cell_sorted = Some(PartStyle(
            StyleRefinement::default()
                .text_color(Palette::primary)
                .into(),
        ));
        styles.header_cell_selected = Some(PartStyle(
            StyleRefinement::default().bg(Palette::active_item).into(),
        ));
        styles.resize_handle = Some(PartStyle(
            StyleRefinement::default()
                .w(px(1.0))
                .bg(Palette::border)
                .into(),
        ));
        styles.row = Some(PartStyle(
            StyleRefinement::default()
                .bg(Palette::card)
                .border_b_1()
                .border_color(move || Palette::border().opacity(0.55))
                .into(),
        ));
        styles.row_odd = Some(PartStyle(
            StyleRefinement::default()
                .bg(move || Palette::surface().opacity(0.45))
                .into(),
        ));
        styles.row_hover = Some(PartStyle(
            StyleRefinement::default().bg(Palette::active_item).into(),
        ));
        styles.row_selected = Some(PartStyle(
            StyleRefinement::default()
                .bg(move || Palette::primary().opacity(0.15))
                .into(),
        ));
        styles.row_active = Some(PartStyle(
            StyleRefinement::default()
                .bg(move || Palette::primary().opacity(0.2))
                .into(),
        ));
        styles.cell = Some(PartStyle(
            StyleRefinement::default()
                .px_2p5()
                .text_size(px(12.5))
                .text_color(Palette::ink_body)
                .into(),
        ));
        styles.empty = Some(PartStyle(
            StyleRefinement::default()
                .flex_1()
                .items_center()
                .justify_center()
                .p_6()
                .into(),
        ));

        let table = nsh_base::data_table()
            .accessibility_label(accessibility_label)
            .row_height(px(30.0))
            .header_height(Some(px(34.0)))
            .stripe(true)
            .column_selectable(false)
            .columns(table_columns)
            .sort(sort_prop)
            .render_header_cell(move |cell: &DataTableHeaderCell| {
                let align = table_columns.with_untracked(|cols| {
                    cols.iter()
                        .find(|c| c.key == cell.key)
                        .map_or(DataTableAlign::Start, |c| c.align)
                });

                let is_sorted = cell.sort.is_some();

                let mut label = text(cell.title.clone())
                    .min_w(px(0.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if is_sorted {
                        Palette::primary
                    } else {
                        Palette::ink_muted
                    })
                    .truncate();

                if align == DataTableAlign::Start {
                    label = label.flex_1();
                }

                let mut row = view()
                    .test_id(&format!("sort-header-{}", cell.key))
                    .w_full()
                    .h_full()
                    .px_2p5()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .hover(|s| s.bg(Palette::active_item))
                    .active(|s| s.bg(Palette::border))
                    .transition_colors()
                    .duration(move || MotionTokens::duration_ms(MotionTokens::INSTANT_MS))
                    .ease_out()
                    .map(|v| match align {
                        DataTableAlign::Start => v.justify_start(),

                        DataTableAlign::Center => v.justify_center(),

                        DataTableAlign::End => v.justify_end(),
                    })
                    .child(label);

                if let Some(dir) = cell.sort {
                    let (tid, icon) = match dir {
                        DataTableSortDirection::Ascending => {
                            ("sort-chevron-up", IconKind::ChevronUp)
                        }

                        DataTableSortDirection::Descending => {
                            ("sort-chevron-down", IconKind::ChevronDown)
                        }
                    };

                    row = row.child(icon.render(px(13.0), Palette::primary).test_id(tid));
                }

                row
            })
            .on_column_press(move |ev: &DataTableColumnPress| {
                let Some(key) = table_columns.with_untracked(|cols| {
                    cols.get(ev.column as usize)
                        .and_then(|c| K::from_key(c.key.as_ref()))
                }) else {
                    return;
                };

                sort_signal.update(|current| {
                    let next_asc = match *current {
                        Some(spec) if spec.key == key => !spec.ascending,

                        _ => key.default_ascending(),
                    };

                    *current = Some(SortSpec {
                        key,
                        ascending: next_asc,
                    });
                });
            })
            .styles(styles);

        match Fonts::sans_stack() {
            Some(sans) => table.font_family(sans),

            None => table,
        }
    }

    /// 文件系统语义容量条（封装 `nsh_base::progress`，支持高占用色彩跃迁与平滑过渡）。
    pub fn capacity_bar(percent: f64, label: impl Into<SharedString>) -> View {
        let clamped = percent.clamp(0.0, 100.0);
        let text_label = label.into();

        let bar = nsh_base::progress()
            .value(clamped as f32)
            .accessibility_label(format!("已用 {text_label}"))
            .w_full()
            .h(px(18.0))
            .relative()
            .track_style(|s| {
                s.w_full()
                    .h_full()
                    .rounded_sm()
                    .overflow_hidden()
                    .bg(Palette::bar_track)
                    .border_1()
                    .border_color(Palette::border)
            })
            .indicator_style(move |s| {
                s.h_full()
                    .bg(move || Palette::capacity_tone(clamped))
                    .transition_all()
                    .duration(move || MotionTokens::duration_ms(MotionTokens::FAST_MS))
                    .ease_out()
            });

        view()
            .w_full()
            .h(px(18.0))
            .relative()
            .justify_center()
            .child(bar)
            .child(
                view()
                    .absolute()
                    .inset(px(0.0))
                    .items_center()
                    .justify_center()
                    .pointer_events(PointerEvents::None)
                    .child(
                        Self::numeric_text(text_label, px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if clamped >= 56.0 {
                                Palette::primary_fg
                            } else {
                                Palette::ink
                            }),
                    ),
            )
    }

    /// 主题常规无衬线字体 + OpenType 等宽数字（`tabular-nums`）文本节点。
    pub fn numeric_text(content: impl IntoReactive<SharedString>, size: Points) -> Text {
        let t = text(content)
            .text_size(size)
            .text_color(Palette::ink)
            .tabular_nums();

        match Fonts::sans_stack() {
            Some(sans) => t.font_family(sans),

            None => t,
        }
    }

    /// 等宽代码/路径/快捷键文本节点。
    pub fn mono_text(content: impl IntoReactive<SharedString>, size: Points) -> Text {
        let t = text(content).text_size(size).text_color(Palette::ink);

        match Fonts::mono_stack() {
            Some(mono) => t.font_family(mono),

            None => t,
        }
    }

    /// 弹出菜单表面样式。
    pub fn popup_surface(s: StyleRefinement) -> StyleRefinement {
        s.min_w(px(210.0))
            .p_1()
            .rounded(Palette::radius)
            .bg(Palette::popover)
            .border_1()
            .border_color(Palette::border)
            .shadow_lg()
            .transition_all()
            .duration(move || MotionTokens::duration_ms(MotionTokens::FAST_MS))
            .ease_out()
    }

    /// 弹出菜单首帧样式。
    pub fn popup_starting_style(s: StyleRefinement) -> StyleRefinement {
        s.opacity(0.0)
            .scale(MotionTokens::ENTER_SCALE)
            .translate_y(px(MotionTokens::DISTANCE_XS))
            .duration(move || MotionTokens::duration_ms(MotionTokens::FAST_MS))
            .ease_out()
    }

    /// 弹出菜单退出样式。
    pub fn popup_ending_style(s: StyleRefinement) -> StyleRefinement {
        s.opacity(0.0)
            .scale(MotionTokens::ENTER_SCALE)
            .duration(move || MotionTokens::duration_ms(MotionTokens::INSTANT_MS))
            .ease_in()
    }

    /// 顶栏锚定操作菜单。
    pub fn action_menu(trigger: impl IntoElement) -> MenuElement {
        nsh_base::menu()
            .trigger(trigger)
            .placement(Placement::Bottom)
            .align(Align::End)
            .offset(px(6.0))
            .margin(px(8.0))
            .popup_style(Self::popup_surface)
            .popup_starting_style(Self::popup_starting_style)
            .popup_ending_style(Self::popup_ending_style)
    }

    /// 受控菜单（应用自绘，与工具栏菜单同一套 token 与动效）。
    ///
    /// `trigger` 是锚点元素：把它放在要弹出的位置（通常是一个零尺寸的绝对定位视图），
    /// 菜单就会从该点向下展开；`open` 由调用方控制，关闭时通过 `on_open_change` 回报。
    pub fn point_menu(
        trigger: impl IntoElement,
        open: impl Fn() -> bool + 'static,
        on_open_change: impl Fn(bool) + 'static,
    ) -> MenuElement {
        nsh_base::menu()
            .trigger(trigger)
            .open(move || Some(open()))
            .on_open_change(move |ev: &MenuEvent| {
                if let MenuEvent::OpenChange(next, _) = ev {
                    on_open_change(*next);
                }
            })
            .placement(Placement::Bottom)
            .align(Align::Start)
            .offset(px(0.0))
            .margin(px(8.0))
            .popup_style(Self::popup_surface)
            .popup_starting_style(Self::popup_starting_style)
            .popup_ending_style(Self::popup_ending_style)
    }

    /// 级联子菜单（尾随 ChevronRight 表示可展开）。
    pub fn submenu_item(icon: IconKind, label: impl IntoReactive<SharedString>) -> SubmenuElement {
        let row = view()
            .flex_row()
            .items_center()
            .gap_2()
            .child(icon.render(px(14.0), Palette::ink_muted))
            .child(
                text(label)
                    .whitespace_nowrap()
                    .text_size(px(13.0))
                    .text_color(Palette::ink),
            );

        let trigger = MotionTokens::row_transition(row)
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .hover(|s| s.bg(Palette::active_item))
            .active(|s| s.bg(Palette::border))
            .focus_visible(|s| s.bg(Palette::active_item))
            .child(IconKind::ChevronRight.render(px(12.5), Palette::ink_subtle));

        nsh_base::submenu().offset(px(2.0)).trigger(trigger)
    }

    /// 菜单普通动作项（支持可选快捷键提示与危险语义）。
    pub fn menu_item(
        icon: Option<IconKind>,
        label: impl IntoReactive<SharedString>,
        shortcut: Option<&'static str>,
        danger: bool,
        on_select: impl Fn() + 'static,
    ) -> MenuItemElement {
        let icon_color = if danger {
            Palette::danger
        } else {
            Palette::ink_muted
        };
        let label_color = if danger {
            Palette::danger
        } else {
            Palette::ink
        };

        let mut item = MotionTokens::row_transition(nsh_base::menu_item().destructive(danger))
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_4()
            .hover(|s| s.bg(Palette::active_item))
            .active(|s| s.bg(Palette::border))
            .focus_visible(|s| s.bg(Palette::active_item))
            .disabled_style(|s| s.opacity(Palette::disabled_opacity()))
            .on_select(on_select);

        let mut left = view().flex_row().items_center().gap_2();
        if let Some(kind) = icon {
            left = left.child(kind.render(px(14.0), icon_color));
        } else {
            left = left.child(view().size(px(14.0)));
        }

        left = left.child(
            text(label)
                .whitespace_nowrap()
                .text_size(px(13.0))
                .text_color(label_color),
        );
        item = item.child(left);

        if let Some(hint) = shortcut {
            item = item.child(
                Self::mono_text(hint, px(11.5))
                    .whitespace_nowrap()
                    .text_color(Palette::ink_muted),
            );
        }

        item
    }

    /// 菜单单选项（如「活动的进程 / 全部进程 / 我的进程」）。
    pub fn menu_radio_item(
        label: impl IntoReactive<SharedString>,
        checked: impl Fn() -> bool + Copy + 'static,
        on_select: impl Fn() + 'static,
    ) -> MenuItemElement {
        MotionTokens::row_transition(nsh_base::menu_item())
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .flex_row()
            .items_center()
            .gap_2()
            .role(AccessibilityRole::MenuItemRadio)
            .checked(move || Some(checked()))
            .hover(|s| s.bg(Palette::active_item))
            .active(|s| s.bg(Palette::border))
            .focus_visible(|s| s.bg(Palette::active_item))
            .indicator_style(|s| {
                s.size(px(14.0))
                    .items_center()
                    .justify_center()
                    .opacity(0.0)
                    .checked(|c| c.opacity(1.0))
            })
            .indicator(view().size(px(8.0)).rounded_full().bg(Palette::primary))
            .on_select(on_select)
            .child(
                text(label)
                    .whitespace_nowrap()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || {
                        if checked() {
                            Palette::primary()
                        } else {
                            Palette::ink()
                        }
                    }),
            )
    }

    /// 菜单复选项（如「显示依赖关系」）。
    pub fn menu_checkbox_item(
        label: impl IntoReactive<SharedString>,
        shortcut: Option<&'static str>,
        checked: impl Fn() -> bool + Copy + 'static,
        on_select: impl Fn() + 'static,
    ) -> MenuItemElement {
        let mut item = MotionTokens::row_transition(nsh_base::menu_item())
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_4()
            .role(AccessibilityRole::MenuItemCheckbox)
            .checked(move || Some(checked()))
            .hover(|s| s.bg(Palette::active_item))
            .active(|s| s.bg(Palette::border))
            .focus_visible(|s| s.bg(Palette::active_item))
            .indicator_style(|s| {
                s.size(px(14.0))
                    .items_center()
                    .justify_center()
                    .opacity(0.0)
                    .checked(|c| c.opacity(1.0))
            })
            .indicator(IconKind::Check.render(px(13.0), Palette::primary))
            .on_select(on_select)
            .child(
                text(label)
                    .whitespace_nowrap()
                    .text_size(px(13.0))
                    .text_color(Palette::ink),
            );

        if let Some(hint) = shortcut {
            item = item.child(
                Self::mono_text(hint, px(11.5))
                    .whitespace_nowrap()
                    .text_color(Palette::ink_muted),
            );
        }

        item
    }

    /// 菜单分割线。
    pub fn menu_separator() -> MenuSeparatorElement {
        nsh_base::menu_separator()
            .my_1()
            .h(px(1.0))
            .w_full()
            .bg(Palette::border)
    }

    /// 卡片表面容器。
    pub fn card_surface() -> View {
        view()
            .rounded(Palette::radius)
            .bg(Palette::card)
            .border_1()
            .border_color(Palette::border)
    }

    /// 区块标题（带 `AccessibilityRole::Header`）。
    pub fn section_title(title: impl IntoReactive<SharedString>, text_size: Points) -> Text {
        text(title)
            .role(AccessibilityRole::Header)
            .text_size(text_size)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(Palette::ink)
    }

    /// 键值属性行。
    pub fn kv_row(
        key: impl IntoReactive<SharedString>,
        value: impl Fn() -> String + 'static,
        value_style: KvValueStyle,
    ) -> View {
        let val = match value_style {
            KvValueStyle::Plain => text(value).text_size(px(12.5)).text_color(Palette::ink),

            KvValueStyle::Tabular => Self::numeric_text(value, px(12.5)),

            KvValueStyle::Mono => Self::mono_text(value, px(12.5)),
        };

        view()
            .w_full()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .py_1()
            .child(
                text(key)
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .text_size(px(12.5))
                    .text_color(Palette::ink_muted),
            )
            .child(val.flex_1().min_w(px(0.0)).text_right().truncate())
    }

    /// 上下堆叠的键值行（标签在上、值在下，对齐 GNOME 属性页的长文本字段）。
    pub fn kv_block(
        label: impl IntoReactive<SharedString>,
        value: impl Fn() -> String + 'static,
        value_style: KvValueStyle,
    ) -> View {
        let val = match value_style {
            KvValueStyle::Plain => text(value).text_size(px(13.0)).text_color(Palette::ink),

            KvValueStyle::Tabular => Self::numeric_text(value, px(13.0)),

            KvValueStyle::Mono => Self::mono_text(value, px(12.0)).text_color(Palette::ink_muted),
        };

        view()
            .w_full()
            .flex_col()
            .gap_0p5()
            .child(
                text(label)
                    .text_size(px(11.5))
                    .text_color(Palette::ink_subtle),
            )
            .child(val.w_full().min_w(px(0.0)))
    }

    /// 属性弹窗中的分组标题卡片：标题 + 白卡内以发丝线分隔的多行。
    pub fn property_section(title: &'static str, rows: Vec<AnyElement>) -> View {
        let mut card = Self::card_surface().w_full().flex_col().overflow_hidden();
        let count = rows.len();

        for (idx, row) in rows.into_iter().enumerate() {
            card = card.child(view().w_full().px_3p5().py_2().child(row));
            if idx + 1 < count {
                card = card.child(view().w_full().h(px(1.0)).bg(Palette::border));
            }
        }

        view()
            .w_full()
            .flex_col()
            .gap_1p5()
            .child(
                text(title)
                    .role(AccessibilityRole::Header)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(Palette::ink)
                    .px_1(),
            )
            .child(card)
    }

    /// 弹窗底部操作栏（左侧状态或说明，右侧操作按钮组）。
    pub fn dialog_footer(
        leading: Option<AnyElement>,
        actions: Vec<AnyElement>,
    ) -> impl IntoElement {
        let mut bar = view().w_full().flex_row().items_center().gap_2p5();

        if let Some(leading) = leading {
            bar = bar.child(view().flex_1().min_w(px(0.0)).child(leading));
        } else {
            bar = bar.child(view().flex_1());
        }

        for action in actions {
            bar = bar.child(action);
        }

        view()
            .w_full()
            .px_4()
            .py_2p5()
            .bg(Palette::surface)
            .border_t_1()
            .border_color(Palette::border)
            .child(bar)
    }

    /// 复选行（封装 `nsh_base::checkbox`，左侧标签、右侧方框，用于亲和性核心选择）。
    ///
    /// `enabled` 为假时整行不可勾选、不可按压：读取失败的未知态不能留可编辑入口，
    /// 否则用户点一下就会把「未知」变成「已选」，连带解锁本应禁用的提交按钮。
    pub fn checkbox_row(
        label: impl IntoReactive<SharedString>,
        checked: impl Fn() -> bool + Copy + 'static,
        enabled: impl Fn() -> bool + Copy + 'static,
        on_change: impl Fn(bool) + 'static,
    ) -> impl IntoElement {
        nsh_base::checkbox()
            .checked(checked)
            .disabled(move || !enabled())
            .role(Some(AccessibilityRole::Checkbox))
            .on_change(move |next: &bool| on_change(*next))
            .w_full()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3p5()
            .py_2()
            .rounded_md()
            .hover(|s| s.bg(Palette::active_item))
            .active(|s| s.bg(Palette::border))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(Palette::ring))
            .disabled_style(|s| s.opacity(Palette::disabled_opacity()))
            .child(text(label).text_size(px(13.0)).text_color(Palette::ink))
            .indicator_style(|s| {
                s.size(px(16.0))
                    .items_center()
                    .justify_center()
                    .rounded_xs()
                    .border_1()
                    .border_color(Palette::border_strong)
                    .bg(Palette::card)
                    .checked(|c| c.bg(Palette::primary).border_color(Palette::primary))
            })
            .indicator(IconKind::Check.render(px(12.0), Palette::primary_fg))
    }

    /// 语义徽标。
    pub fn badge(
        label: impl IntoReactive<SharedString>,
        tone: impl Fn() -> BadgeTone + Copy + 'static,
        text_size: Points,
    ) -> View {
        view()
            .flex_shrink_0()
            .px_2()
            .py_0p5()
            .rounded_md()
            .bg(move || tone().bg())
            .border_1()
            .border_color(Palette::border)
            .child(
                text(label)
                    .whitespace_nowrap()
                    .text_size(text_size)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || tone().fg()),
            )
    }

    /// 图例色块（用于 CPU 各核色卡与磁盘行内图例）。
    pub fn legend_swatch(size: LegendSize, color: impl IntoReactive<AdaptiveColor>) -> View {
        let swatch = view().flex_shrink_0().rounded_xs().bg(color);

        match size {
            LegendSize::Sm => swatch.size(px(10.0)),

            LegendSize::Lg => swatch
                .w(px(22.0))
                .h(px(14.0))
                .border_1()
                .border_color(move || Palette::border().opacity(0.5)),
        }
    }

    /// 偏好设置中的分组白卡与单行控制容器。
    pub fn preference_row(
        label: &'static str,
        description: Option<&'static str>,
        control: impl IntoElement,
    ) -> View {
        let mut left = view().flex_1().min_w(px(0.0)).flex_col().gap_0p5().child(
            text(label)
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(Palette::ink),
        );

        if let Some(desc) = description {
            left = left.child(
                text(desc)
                    .text_size(px(11.5))
                    .text_color(Palette::ink_muted),
            );
        }

        view()
            .w_full()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_4()
            .px_3p5()
            .py_2p5()
            .child(left)
            .child(control)
    }
}
