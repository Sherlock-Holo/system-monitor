//! 编译期 `nsh.json` 清单的运行时支持：清单数据与引擎根的组装。
//!
//! 清单由 `nsh_manifest_macros::define_manifest!` 在编译期用 nsh 自己的解析器整份校验过，
//! 所以这里不再有回退与告警：能编译通过，配置就一定是运行时读得懂的。

pub use nsh_base::Theme;
use nsh_core::JsonValue;
pub use nsh_core::desktop::MainWindowOptions;
pub use nsh_core::element::{FONT_MONO, FONT_SANS, Root, Tokens};
pub use nsh_core::geometry;
pub use nsh_core::platform::Appearance;
use nsh_core::prelude::Component;
pub use nsh_manifest_macros::define_manifest;

/// 主题里的字体 token。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeFont {
    /// 正文字体（`font-sans`），由根控件设置完整字体栈。
    Sans,
    /// 等宽字体（`font-mono`），写回主题 token。
    Mono,
}

impl ThemeFont {
    fn token(self) -> &'static str {
        match self {
            Self::Sans => FONT_SANS,

            Self::Mono => FONT_MONO,
        }
    }
}

/// 编译期校验过的 `nsh.json` 清单，随二进制一起发布。
#[derive(Debug, Clone, Copy)]
pub struct ManifestData {
    /// 应用的显示名（`nsh.json` 的 `name`）。
    pub name: &'static str,
    /// 反向域名形式的应用 id（`id`）。
    pub app_id: &'static str,
    /// 版本号（`version`）。
    pub version: &'static str,
    /// 构建号（`build`）。
    pub build: u64,
    /// 应用要求的明暗外观（`appearance`）。
    pub appearance: Appearance,
    /// 主窗口标题（`window.title`，缺省为应用名）。
    pub window_title: &'static str,
    /// 主窗口的初始尺寸，单位点（`window.defaultSize`）。
    pub window_size: (i32, i32),
    /// 主题文件的内容（`theme`）。
    pub theme_json: Option<&'static str>,
    /// 主窗口创建项的原始 JSON（`window`）。
    pub main_window_json: &'static str,
    /// 应用认领的 URL scheme（`schemes`）。
    pub url_schemes: &'static [&'static str],
    /// 应用声明可访问的能力，原始 JSON（`capabilities`）。
    pub capabilities_json: Option<&'static str>,
}

impl ManifestData {
    /// 主题文件的内容（未配置主题时为 `None`）。
    pub fn theme_json(&self) -> Option<&'static str> {
        self.theme_json
    }

    /// 主窗口的启动选项：`window` 已由编译期校验，这里只是同一次解析的运行时重放。
    ///
    /// # Panics
    ///
    /// 清单不会在这里解析失败：`MainWindowOptions::from_json` 在宏展开时已经接受过同一段 JSON。
    /// 走到这里说明生成的内容被改过（例如有人手写 `ManifestData`），那是编程错误。
    pub fn main_window(&self) -> MainWindowOptions {
        let json: JsonValue = serde_json::from_str(self.main_window_json)
            .expect("nsh.json's window was checked at build time");

        MainWindowOptions::from_json(&json).expect("nsh.json's window was checked at build time")
    }

    /// 清单的主题。条目与取值都在编译期校验过，读不懂在构建时就已失败。
    ///
    /// # Panics
    ///
    /// 同 [`ManifestData::main_window`]：主题在宏展开时已被 `Theme::from_json_lenient` 整份读下。
    pub fn theme(&self) -> Theme {
        let Some(json) = self.theme_json else {
            return Theme::default();
        };

        let (theme, ignored) =
            Theme::from_json_lenient(json).expect("nsh.json's theme was checked at build time");
        assert!(
            ignored.is_empty(),
            "nsh.json's theme was checked at build time: {ignored:?}"
        );

        theme
    }

    /// `cssVars.theme` 里该字体的族列表原文。
    ///
    /// 未配置主题，或主题里没有这个字体时为 `None`。`nsh-base` 解析主题时只保留列表的第一个族；
    /// 这里返回完整 CSS `font-family` 字符串，供根控件 `.font_family(...)` 使用。
    ///
    /// # Panics
    ///
    /// 主题 JSON 读不懂，`cssVars` / `theme` 不是对象，或该字体的值不是字符串。
    /// 清单在编译期已经校验过，走到这里是编程错误。
    pub fn theme_font(&self, font: ThemeFont) -> Option<String> {
        let json = self.theme_json?;

        let value: JsonValue =
            serde_json::from_str(json).expect("nsh.json's theme was checked at build time");

        let vars = value.get("cssVars")?;

        assert!(
            vars.is_object(),
            "nsh.json's theme was checked at build time"
        );

        let theme = vars.get("theme")?;

        assert!(
            theme.is_object(),
            "nsh.json's theme was checked at build time"
        );

        match theme.get(font.token()) {
            None => None,

            Some(JsonValue::String(family)) => Some(family.clone()),

            Some(_) => panic!(
                "nsh.json's theme font `{}` was checked at build time",
                font.token()
            ),
        }
    }

    /// 主题 tokens：`font-mono` 用 `cssVars.theme` 的完整字体栈覆盖（解析器会截成单族）；
    /// `font-sans` 留给根控件 `.font_family(...)` 设置。
    fn theme_tokens(&self) -> Tokens {
        let mut tokens = self.theme().into_tokens();

        if let Some(mono) = self.theme_font(ThemeFont::Mono) {
            tokens.set_font(FONT_MONO, mono);
        }

        tokens
    }

    /// 以根组件 `C` 为内容的引擎根，绑定清单里的 id、外观、主题、能力与主窗口选项。
    pub fn root<C>(&self) -> Root
    where
        C: Component,
        C::Props: Default,
    {
        let root = Root::of::<C>()
            .app_id(self.app_id)
            .tokens(self.theme_tokens())
            .appearance(self.appearance)
            .main_window(self.main_window())
            .url_schemes(self.url_schemes.iter().copied());

        match self.capabilities_json {
            Some(json) => root.capabilities_json(json),

            None => root,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: ManifestData = ManifestData {
        name: "sample",
        app_id: "io.example.sample",
        version: "1.2.3",
        build: 7,
        appearance: Appearance::Dark,
        window_title: "Sample",
        window_size: (800, 600),
        theme_json: None,
        main_window_json: "{}",
        url_schemes: &[],
        capabilities_json: None,
    };

    #[test]
    fn an_empty_window_configuration_opens_by_default() {
        assert_eq!(SAMPLE.main_window().default_size, None);
        assert!(!SAMPLE.main_window().restore_bounds);
    }

    #[test]
    fn a_window_configuration_reads_through_the_platform_parser() {
        let configured = ManifestData {
            main_window_json: r#"{"defaultSize":{"width":800,"height":600}}"#,
            ..SAMPLE
        };
        let size = configured.main_window().default_size.expect("a size");

        assert_eq!(size.width.0, 800.0);
        assert_eq!(size.height.0, 600.0);
    }

    #[test]
    fn without_a_theme_file_the_default_one_applies() {
        assert_eq!(SAMPLE.theme_json(), None);
        assert_eq!(SAMPLE.theme(), Theme::default());
    }

    #[test]
    fn a_theme_file_overrides_the_default_tokens() {
        let themed = ManifestData {
            theme_json: Some(r##"{"cssVars":{"light":{"primary":"#ff0000"}}}"##),
            ..SAMPLE
        };
        assert_ne!(themed.theme().primary, Theme::default().primary);
    }

    #[test]
    fn theme_font_keeps_the_full_css_family_list() {
        let themed = ManifestData {
            theme_json: Some(
                r##"{ "cssVars": { "theme": {
                    "font-sans": "\"Noto Sans CJK SC\", \"Noto Sans\", sans-serif",
                    "font-mono": "\"Cascadia Code\", monospace"
                } } }"##,
            ),
            ..SAMPLE
        };

        assert_eq!(
            themed.theme_font(ThemeFont::Sans).as_deref(),
            Some("\"Noto Sans CJK SC\", \"Noto Sans\", sans-serif")
        );
        assert_eq!(
            themed.theme_font(ThemeFont::Mono).as_deref(),
            Some("\"Cascadia Code\", monospace")
        );

        // nsh-base 只保留第一个族；完整栈由 theme_font / 根控件使用。
        assert_eq!(
            themed.theme().font_sans.as_deref(),
            Some("Noto Sans CJK SC")
        );
        assert_eq!(themed.theme().font_mono.as_deref(), Some("Cascadia Code"));

        let tokens = themed.theme_tokens();
        assert_eq!(
            tokens.font(FONT_MONO).map(|f| &**f),
            Some("\"Cascadia Code\", monospace")
        );
    }

    #[test]
    fn theme_font_is_absent_when_the_theme_does_not_set_it() {
        assert_eq!(SAMPLE.theme_font(ThemeFont::Sans), None);

        let themed = ManifestData {
            theme_json: Some(r##"{"cssVars":{"light":{"primary":"#ff0000"}}}"##),
            ..SAMPLE
        };

        assert_eq!(themed.theme_font(ThemeFont::Sans), None);
        assert_eq!(themed.theme_font(ThemeFont::Mono), None);
    }
}
