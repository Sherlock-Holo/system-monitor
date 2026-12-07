//! 可拖动标题栏：整条可拖动、标题精确居中，平台不画窗口按钮时用 macOS 风格交通灯按钮。
//!
//! 0.7 的 `nsh_base::title_bar` 只让出系统窗口按钮的位置，不画 Wayland 客户端装饰的按钮；
//! 这里在 `desktop::title_bar()` 的让位信息之上保留自绘标题栏，覆盖 GNOME、sway 等
//! 没有服务端装饰的桌面。

#[cfg(target_os = "linux")]
use std::env;

use nsh_base::theme;
#[cfg(target_os = "linux")]
use nsh_core::desktop::WindowFrameStyle;
use nsh_core::desktop::{
    TitleBarOptions, TitleBarStyle, WindowAttributes, WindowControl, WindowMode,
};
use nsh_core::element::{ImageSrc, desktop};
use nsh_core::prelude::*;

/// 标题栏的默认高度。
const DEFAULT_HEIGHT: f32 = 38.0;

/// 窗口按钮的直径。
const BUTTON_SIZE: f32 = 16.0;

/// 按钮图标的边长。
const ICON_SIZE: f32 = 9.0;

/// 按钮之间的间距。
const BUTTON_GAP: f32 = 14.0;

/// 标题字号。
const TITLE_SIZE: f32 = 13.0;

/// 悬停过渡时长。
const HOVER_MS: f32 = 150.0;

/// 最小化按钮的颜色。
const MINIMIZE_COLOR: u32 = 0xf1be3e;

/// 最大化 / 还原按钮的颜色。
const MAXIMIZE_COLOR: u32 = 0x27a67e;

/// 关闭按钮的颜色。
const CLOSE_COLOR: u32 = 0xe95458;

/// 表明 Wayland 会话的环境变量。
#[cfg(target_os = "linux")]
const WAYLAND_DISPLAY: &str = "WAYLAND_DISPLAY";

/// 桌面名称的环境变量。
#[cfg(target_os = "linux")]
const DESKTOP_ENV: &str = "XDG_CURRENT_DESKTOP";

/// 会话桌面名称的环境变量（`XDG_CURRENT_DESKTOP` 未设置时使用）。
#[cfg(target_os = "linux")]
const SESSION_DESKTOP_ENV: &str = "XDG_SESSION_DESKTOP";

/// 自己画服务端标题栏的 Wayland 桌面。
#[cfg(any(target_os = "linux", test))]
const SERVER_DECORATED_DESKTOPS: [&str; 2] = ["KDE", "plasma"];

/// 标题栏，由 [`title_bar()`] 构造。
pub struct TitleBar {
    height: Option<Points>,
    title: Option<Reactive<SharedString>>,
    show_controls: bool,
}

/// 一条标题栏。
pub fn title_bar() -> TitleBar {
    TitleBar {
        height: None,
        title: None,
        show_controls: true,
    }
}

impl TitleBar {
    /// 标题栏高度（同时作为隐藏原生标题栏后平台留出的高度）。
    pub fn height(mut self, height: impl Into<Points>) -> Self {
        self.height = Some(height.into());

        self
    }

    /// 居中显示的标题。
    pub fn title(mut self, title: impl IntoReactive<SharedString>) -> Self {
        self.title = Some(title.into_reactive());

        self
    }

    /// 平台不画窗口按钮时，是否由本组件画出交通灯按钮（默认画）。
    pub fn show_controls(mut self, show: bool) -> Self {
        self.show_controls = show;

        self
    }
}

/// 窗口按钮由谁画（仅 Linux Wayland 会区分合成器与客户端自绘）。
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowControls {
    /// 平台画：系统标题栏或平台覆盖在窗口上的按钮。
    Platform,
    /// 本标题栏画：Wayland 客户端装饰桌面不请求平台按钮。
    Own,
}

/// 当前进程的显示服务器。
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DisplayServer {
    Wayland,
    Other,
}

#[cfg(target_os = "linux")]
impl DisplayServer {
    fn current() -> Self {
        match env::var_os(WAYLAND_DISPLAY) {
            Some(display) if !display.is_empty() => Self::Wayland,

            _ => Self::Other,
        }
    }
}

/// Wayland 合成器是否自己画标题栏。
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WaylandDecorations {
    /// KDE 等合成器画服务端标题栏。
    Server,
    /// GNOME、sway 等把整条装饰交给客户端。
    Client,
}

#[cfg(any(target_os = "linux", test))]
impl WaylandDecorations {
    /// `desktop` 是 `XDG_CURRENT_DESKTOP` 的值（`ubuntu:GNOME`、`KDE` 等）。
    fn from_desktop(desktop: &str) -> Self {
        let server = desktop.split(':').any(|part| {
            SERVER_DECORATED_DESKTOPS
                .iter()
                .any(|server| part.eq_ignore_ascii_case(server))
        });

        match server {
            true => Self::Server,

            false => Self::Client,
        }
    }
}

impl IntoElement for TitleBar {
    fn into_element(self) -> AnyElement {
        let height = self.height.unwrap_or(px(DEFAULT_HEIGHT));

        let window = desktop::current_window();

        // 平台画按钮时，隐藏原生标题栏并声明高度，让平台知道按钮要占多宽；
        // Wayland 下平台不画装饰，整条标题栏（包括按钮）都由本组件负责。
        // 重复设置相同的属性不会产生新的平台命令（核心只发送差异）。
        window.set(Self::window_attributes(height));

        let area = computed({
            let window = window.clone();

            move || window.title_bar()
        });

        let allow_own_controls = self.allows_own_controls();

        let reserved = computed(move || Self::reserved_width_for(allow_own_controls, area.get()));

        view()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .relative()
            .h(height)
            .w_full()
            .bg(Tokens::bar())
            .border_b_1()
            .border_b_color(Tokens::bar_border())
            .window_drag(true)
            .child(
                view()
                    .h_full()
                    .w(move || Length::from(area.get().left))
                    .flex_shrink_0(),
            )
            .child(view().flex_1().h_full())
            .child(
                when(move || reserved.get().is_none(), {
                    let window = window.clone();

                    move || Self::controls(window.clone())
                })
                .otherwise(move || {
                    view()
                        .h_full()
                        .w(move || Length::from(reserved.get().unwrap_or(Points::ZERO)))
                        .flex_shrink_0()
                }),
            )
            .child(self.centered_title(window))
            .into_element()
    }
}

impl TitleBar {
    /// 是否允许在平台未回报按钮区域时由本组件自绘交通灯按钮。
    ///
    /// macOS / Windows 始终由平台负责窗口按钮，编译期关闭自绘回退，
    /// 避免首帧未收到 `WindowEvent::TitleBar` 或全屏时误画自绘按钮。
    fn allows_own_controls(&self) -> bool {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            let _ = self.show_controls;

            false
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            self.show_controls
        }
    }

    /// 平台自己画窗口按钮（Windows 与带客户端装饰的 Linux 在右侧，macOS 的交通灯在左侧）时
    /// 要让出的宽度；`None` 表示由本组件画按钮。
    fn reserved_width_for(allow_own_controls: bool, area: Edges<Points>) -> Option<Points> {
        match area {
            // macOS 的交通灯在左侧且始终保留，此时右侧不能再画一套。
            Edges { left, .. } if left > Points::ZERO => Some(Points::ZERO),

            Edges { right, .. } if right > Points::ZERO => Some(right),

            _ if allow_own_controls => None,

            _ => Some(Points::ZERO),
        }
    }

    /// Linux 桌面由谁画窗口按钮。
    #[cfg(target_os = "linux")]
    fn window_controls() -> WindowControls {
        let display_server = DisplayServer::current();

        // nsh 没有暴露“窗口装饰由谁负责”；Wayland 合成器的差异只能从会话环境判断：
        // `XDG_CURRENT_DESKTOP` 里的 KDE 会画服务端标题栏，GNOME、sway 等不会。
        let desktop = env::var(DESKTOP_ENV)
            .or_else(|_| env::var(SESSION_DESKTOP_ENV))
            .unwrap_or_default();

        let decorations = WaylandDecorations::from_desktop(&desktop);

        Self::linux_window_controls(display_server, decorations)
    }

    /// KDE 等 Wayland 合成器会画服务端标题栏；GNOME、sway 等把整条装饰交给客户端，
    /// 此时由本组件画按钮。
    #[cfg(any(target_os = "linux", test))]
    fn linux_window_controls(
        display_server: DisplayServer,
        decorations: WaylandDecorations,
    ) -> WindowControls {
        if display_server != DisplayServer::Wayland {
            return WindowControls::Platform;
        }

        match decorations {
            WaylandDecorations::Server => WindowControls::Platform,

            WaylandDecorations::Client => WindowControls::Own,
        }
    }

    /// 按平台策略设置窗口：平台画按钮时隐藏标题栏，Wayland 客户端自绘时声明无边框。
    #[cfg(target_os = "linux")]
    fn window_attributes(height: Points) -> WindowAttributes {
        match Self::window_controls() {
            WindowControls::Platform => Self::hidden_title_bar(height),

            WindowControls::Own => {
                // Wayland 合成器不画服务端标题栏；app 自己的窗口仍按无边框打开。
                let mut attributes = WindowAttributes::default();
                attributes.frame = Some(WindowFrameStyle::None);

                attributes
            }
        }
    }

    /// 非 Linux 平台统一隐藏系统标题栏并声明高度，由平台在两侧留白处绘制原生窗口按钮。
    #[cfg(not(target_os = "linux"))]
    fn window_attributes(height: Points) -> WindowAttributes {
        Self::hidden_title_bar(height)
    }

    /// 隐藏原生标题栏，并声明这条标题栏的高度：两侧留白与拖动区由平台据此计算。
    fn hidden_title_bar(height: Points) -> WindowAttributes {
        let mut bar = TitleBarOptions::default();
        bar.style = TitleBarStyle::Hidden;
        bar.height = Some(height);

        let mut attributes = WindowAttributes::default();
        attributes.title_bar = Some(bar);

        attributes
    }

    /// 精确居中的标题：铺满整条并浮在左右留白之上，不接收指针事件。
    fn centered_title(self, window: desktop::WindowRef) -> AnyElement {
        let title = self
            .title
            .unwrap_or(Reactive::Static(SharedString::default()));

        let color = Self::foreground(window);

        view()
            .absolute()
            .inset(px(0.0))
            .items_center()
            .justify_center()
            .pointer_events(PointerEvents::None)
            .child(
                text(title)
                    .text_size(px(TITLE_SIZE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .truncate(),
            )
            .into_element()
    }

    /// 交通灯的三个圆形窗口按钮：最小化、最大化 / 还原、关闭。
    fn controls(window: desktop::WindowRef) -> AnyElement {
        let maximized = window
            .state()
            .is_some_and(|state| state.mode == WindowMode::Maximized);

        let (icon, label) = match maximized {
            true => (Icon::Restore, "还原"),

            false => (Icon::Maximize, "最大化"),
        };

        view()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .gap(px(BUTTON_GAP))
            .pl_2()
            .pr_2p5()
            .child(Self::control(
                Icon::Minimize,
                "最小化",
                WindowControl::Minimize,
                MINIMIZE_COLOR,
                window.clone(),
            ))
            .child(Self::control(
                icon,
                label,
                WindowControl::Maximize,
                MAXIMIZE_COLOR,
                window.clone(),
            ))
            .child(Self::control(
                Icon::Close,
                "关闭",
                WindowControl::Close,
                CLOSE_COLOR,
                window,
            ))
            .into_element()
    }

    /// 一个交通灯按钮：语义上就是系统的那个按钮，悬停时放大并浮出图标。
    fn control(
        icon: Icon,
        label: &'static str,
        control: WindowControl,
        color: u32,
        window: desktop::WindowRef,
    ) -> AnyElement {
        view()
            .group()
            .size(px(BUTTON_SIZE))
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .rounded_full()
            .bg(move || match Self::focused(&window) {
                true => AdaptiveColor::rgb(color, color),

                false => Tokens::foreground_inactive(),
            })
            .hover(move |s| {
                s.scale(1.3)
                    .shadow_md()
                    .shadow_color(rgba((color << 8) | 0x66))
            })
            .transition_transform()
            .duration(move || if reduce_motion() { 0.0 } else { HOVER_MS })
            .ease_out()
            .window_control(control)
            .window_drag(false)
            .optional_label(label)
            .role(AccessibilityRole::Button)
            .child(
                icon.render(px(ICON_SIZE), white())
                    .opacity(0.0)
                    .transition_opacity()
                    .duration(move || if reduce_motion() { 0.0 } else { HOVER_MS })
                    .group_hover(|s| s.opacity(1.0)),
            )
            .into_element()
    }

    /// 有焦点时用标题栏前景色，失焦时用更淡的非活跃色。
    fn foreground(window: desktop::WindowRef) -> Memo<AdaptiveColor> {
        computed(move || match Self::focused(&window) {
            true => Tokens::foreground(),

            false => Tokens::foreground_inactive(),
        })
    }

    fn focused(window: &desktop::WindowRef) -> bool {
        window.state().is_none_or(|state| state.focused)
    }
}

/// `theme.json` 中标题栏相关令牌，缺失时回退到相邻的语义令牌。
struct Tokens;

impl Tokens {
    fn bar() -> AdaptiveColor {
        theme().color("titlebar").unwrap_or_else(|| theme().sidebar)
    }

    fn bar_border() -> AdaptiveColor {
        theme()
            .color("titlebar-border")
            .unwrap_or_else(|| theme().border)
    }

    fn foreground() -> AdaptiveColor {
        theme()
            .color("titlebar-foreground")
            .unwrap_or_else(|| theme().muted_foreground)
    }

    fn foreground_inactive() -> AdaptiveColor {
        theme()
            .color("titlebar-inactive")
            .unwrap_or_else(|| theme().muted_foreground)
    }
}

/// 标题栏按钮上的线性矢量图标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Icon {
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl Icon {
    const fn markup(self) -> &'static str {
        match self {
            Self::Minimize => {
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M5 12h14"/></svg>"#
            }

            Self::Maximize => {
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><rect x="5" y="5" width="14" height="14" rx="2"/></svg>"#
            }

            Self::Restore => {
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><rect x="8" y="8" width="11" height="11" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/></svg>"#
            }

            Self::Close => {
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M6 6l12 12"/><path d="M18 6L6 18"/></svg>"#
            }
        }
    }

    fn render(self, size: Points, color: impl IntoReactive<AdaptiveColor>) -> Svg {
        svg(ImageSrc::svg_markup(self.markup()))
            .size(size)
            .text_color(color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(top: f32, left: f32, right: f32) -> Edges<Points> {
        Edges {
            top: px(top),
            right: px(right),
            bottom: Points::ZERO,
            left: px(left),
        }
    }

    #[test]
    fn the_hidden_title_bar_declares_its_height() {
        let attributes = TitleBar::hidden_title_bar(px(34.0));
        let bar = attributes.title_bar.expect("a title bar");

        assert_eq!(bar.style, TitleBarStyle::Hidden);
        assert_eq!(bar.height, Some(px(34.0)));
    }

    #[test]
    fn wayland_client_decorations_draw_the_buttons_here() {
        use DisplayServer::Wayland;
        use WaylandDecorations::Client;
        use WindowControls::Own;

        assert_eq!(TitleBar::linux_window_controls(Wayland, Client), Own);
    }

    #[test]
    fn server_decorations_keep_the_platform_buttons() {
        use DisplayServer::{Other, Wayland};
        use WaylandDecorations::{Client, Server};
        use WindowControls::Platform;

        // KDE Wayland 自己画标题栏。
        assert_eq!(TitleBar::linux_window_controls(Wayland, Server), Platform);

        // X11 由平台画。
        assert_eq!(TitleBar::linux_window_controls(Other, Client), Platform);
    }

    #[test]
    fn the_desktop_name_says_who_draws_wayland_decorations() {
        use WaylandDecorations::{Client, Server};

        assert_eq!(WaylandDecorations::from_desktop("ubuntu:GNOME"), Client);
        assert_eq!(WaylandDecorations::from_desktop("sway"), Client);
        assert_eq!(WaylandDecorations::from_desktop(""), Client);
        assert_eq!(WaylandDecorations::from_desktop("KDE"), Server);
        assert_eq!(WaylandDecorations::from_desktop("plasma"), Server);
    }

    #[test]
    fn a_platform_bar_reserves_its_width_and_draws_its_own_buttons() {
        // Windows 与带客户端装饰的 Linux：平台上画按钮，右侧让位。
        assert_eq!(
            TitleBar::reserved_width_for(true, area(40.0, 0.0, 138.0)),
            Some(px(138.0))
        );

        // macOS 的交通灯在左侧：右侧不再画一套。
        assert_eq!(
            TitleBar::reserved_width_for(true, area(28.0, 78.0, 0.0)),
            Some(Points::ZERO)
        );

        // 允许自绘且平台未回报按钮区域：由本组件画按钮。
        assert_eq!(
            TitleBar::reserved_width_for(true, area(0.0, 0.0, 0.0)),
            None
        );

        // 禁止自绘（例如编译期关闭的 Windows / macOS 或 show_controls(false)）：
        // 即使首帧尚未收到平台区域或进入全屏，也只让位 0pt，不回退自绘按钮。
        assert_eq!(
            TitleBar::reserved_width_for(false, area(0.0, 0.0, 0.0)),
            Some(Points::ZERO)
        );
    }
}
