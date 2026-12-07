//! 编译期 `nsh.json` 清单与主题绑定。

use crate::App;

nsh_manifest::define_manifest!(App);

#[cfg(test)]
mod tests {
    use nsh_manifest::{Appearance, Theme, geometry};

    use super::*;

    #[test]
    fn compiled_manifest_matches_nsh_json_defaults() {
        assert_eq!(Manifest::name(), "系统监视器");
        assert_eq!(Manifest::app_id(), "io.holo.system_monitor");
        assert_eq!(Manifest::window_title(), "系统监视器");
        assert_eq!(Manifest::window_size(), (1600, 999));
        assert_eq!(Manifest::appearance(), Appearance::System);

        let main = Manifest::main_window();
        assert_eq!(
            main.default_size,
            Some(geometry::Size::new(
                geometry::px(1600.0),
                geometry::px(999.0),
            ))
        );
        assert_eq!(
            main.attributes.min_size,
            Some(Some(geometry::Size::new(
                geometry::px(840.0),
                geometry::px(560.0),
            )))
        );
    }

    #[test]
    fn configured_theme_parses_cleanly_with_no_ignored_entries() {
        let raw = Manifest::DATA
            .theme_json()
            .expect("nsh.json should configure a theme");
        let (theme, ignored) =
            Theme::from_json_lenient(raw).expect("theme JSON should parse cleanly");

        assert!(
            ignored.is_empty(),
            "theme contains unrecognized entries: {ignored:?}"
        );
        assert!(theme.color("chart-mem").is_some());
        assert!(theme.color("chart-swap").is_some());
        assert!(theme.color("chart-net-rx").is_some());
        assert!(theme.color("chart-net-tx").is_some());
        assert!(theme.color("cpu-0").is_some());
        assert!(theme.color("bar-ok").is_some());
    }
}
