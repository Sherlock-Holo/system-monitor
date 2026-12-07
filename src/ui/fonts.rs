//! 主题字体栈解析（正文字体与等宽数字字体）。

use nsh_base::theme;
use nsh_manifest::ThemeFont;

use crate::Manifest;

/// 主题字体栈访问器。
pub struct Fonts;

impl Fonts {
    /// 正文完整 CSS `font-family` 栈。
    pub fn sans_stack() -> Option<String> {
        theme().font_sans.as_ref()?;

        Manifest::DATA.theme_font(ThemeFont::Sans)
    }

    /// 等宽数字/标识符字体栈。
    pub fn mono_stack() -> Option<String> {
        theme().font_mono.as_ref()?;

        Manifest::DATA.theme_font(ThemeFont::Mono)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_stack_starts_with_monospace_family() {
        let stack = Manifest::DATA
            .theme_font(ThemeFont::Mono)
            .expect("theme sets font-mono");
        let first = stack.split(',').next().expect("non-empty").trim();
        let name = first.trim_matches(['"', '\'']);

        assert!(!name.is_empty());
        assert!(
            name.to_lowercase().contains("mono") || name.to_lowercase().contains("cascadia"),
            "unexpected mono font: {name}"
        );
    }
}
