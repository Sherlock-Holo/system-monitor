//! Lucide 风格的 SVG 图标（`rune::Icon` 常量），与主仓 `src/ui/icons.rs` 同一套路径数据。
//!
//! Rune 的图标解析器支持 `<path> <rect> <circle> <line>` 等；`stroke="currentColor"` 时由
//! `rune::icon(..).color(..)` 着色。每个图标内嵌一个根 `<svg viewBox="0 0 24 24">`，保留各自
//! 的 `stroke-width`（2 或 2.2）。

use rune::Icon;

macro_rules! lucide {
    ($name:ident, $file:literal, $width:literal, $body:literal) => {
        pub static $name: Icon = Icon::svg(
            $file,
            concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width=""#,
                stringify!($width),
                r#"" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</svg>"
            ),
        );
    };
}

lucide!(
    ACTIVITY,
    "activity",
    2,
    r#"<path d="M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"/>"#
);
lucide!(
    CPU,
    "cpu",
    2,
    r#"<rect width="16" height="16" x="4" y="4" rx="2"/><rect width="6" height="6" x="9" y="9" rx="1"/><path d="M15 2v2"/><path d="M15 20v2"/><path d="M2 15h2"/><path d="M2 9h2"/><path d="M20 15h2"/><path d="M20 9h2"/><path d="M9 2v2"/><path d="M9 20v2"/>"#
);
lucide!(
    HARD_DRIVE,
    "hard-drive",
    2,
    r#"<line x1="22" x2="2" y1="12" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" x2="6.01" y1="16" y2="16"/><line x1="10" x2="10.01" y1="16" y2="16"/>"#
);
lucide!(
    SEARCH,
    "search",
    2,
    r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#
);
lucide!(
    MORE_VERTICAL,
    "more-vertical",
    2,
    r#"<circle cx="12" cy="12" r="1"/><circle cx="12" cy="5" r="1"/><circle cx="12" cy="19" r="1"/>"#
);
lucide!(
    REFRESH,
    "refresh",
    2,
    r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"#
);
lucide!(
    SLIDERS_HORIZONTAL,
    "sliders-horizontal",
    2,
    r#"<line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/>"#
);
lucide!(
    KEYBOARD,
    "keyboard",
    2,
    r#"<rect width="20" height="16" x="2" y="4" rx="2"/><path d="M6 8h.001"/><path d="M10 8h.001"/><path d="M14 8h.001"/><path d="M18 8h.001"/><path d="M8 12h.001"/><path d="M12 12h.001"/><path d="M16 12h.001"/><path d="M7 16h10"/>"#
);
lucide!(
    INFO,
    "info",
    2,
    r#"<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>"#
);
lucide!(
    FILE_SEARCH,
    "file-search",
    2,
    r#"<path d="M14 2v4a2 2 0 0 0 2 2h4"/><path d="M4.268 21a2 2 0 0 0 1.727 1H18a2 2 0 0 0 2-2V7l-5-5H6a2 2 0 0 0-2 2v3"/><path d="m9 18-1.5-1.5"/><circle cx="5" cy="14" r="3"/>"#
);
lucide!(
    CLOSE,
    "close",
    2,
    r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#
);
lucide!(
    ALERT_CIRCLE,
    "alert-circle",
    2,
    r#"<circle cx="12" cy="12" r="10"/><line x1="12" x2="12" y1="8" y2="12"/><line x1="12" x2="12.01" y1="16" y2="16"/>"#
);
lucide!(
    ARROW_DOWN,
    "arrow-down",
    2.2,
    r#"<path d="M12 5v14"/><path d="m19 12-7 7-7-7"/>"#
);
lucide!(
    ARROW_UP,
    "arrow-up",
    2.2,
    r#"<path d="m5 12 7-7 7 7"/><path d="M12 19V5"/>"#
);
lucide!(
    OCTAGON_X,
    "octagon-x",
    2,
    r#"<path d="m15 9-6 6"/><path d="m9 9 6 6"/><path d="M2.586 16.726A2 2 0 0 1 2 15.312V8.688a2 2 0 0 1 .586-1.414l4.688-4.688A2 2 0 0 1 8.688 2h6.624a2 2 0 0 1 1.414.586l4.688 4.688A2 2 0 0 1 22 8.688v6.624a2 2 0 0 1-.586 1.414l-4.688 4.688a2 2 0 0 1-1.414.586H8.688a2 2 0 0 1-1.414-.586z"/>"#
);
lucide!(
    PAUSE,
    "pause",
    2,
    r#"<rect x="14" y="4" width="4" height="16" rx="1"/><rect x="6" y="4" width="4" height="16" rx="1"/>"#
);
lucide!(PLAY, "play", 2, r#"<polygon points="6 3 20 12 6 21 6 3"/>"#);
lucide!(
    MEMORY_STICK,
    "memory-stick",
    2,
    r#"<path d="M6 19v-3"/><path d="M10 19v-3"/><path d="M14 19v-3"/><path d="M18 19v-3"/><path d="M8 11V9"/><path d="M16 11V9"/><path d="M12 11V9"/><path d="M2 15h20"/><path d="M2 7a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v1.1a2 2 0 0 0 0 3.837V17a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2v-5.1a2 2 0 0 0 0-3.837Z"/>"#
);
lucide!(MINUS, "minus", 2, r#"<path d="M5 12h14"/>"#);
lucide!(
    PLUS,
    "plus",
    2,
    r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#
);
lucide!(
    DISC,
    "disc",
    2,
    r#"<circle cx="12" cy="12" r="10"/><circle cx="12" cy="12" r="2"/>"#
);
lucide!(
    CHEVRON_RIGHT,
    "chevron-right",
    2,
    r#"<path d="m9 18 6-6-6-6"/>"#
);
lucide!(
    GIT_FORK,
    "git-fork",
    2,
    r#"<circle cx="12" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><circle cx="18" cy="6" r="3"/><path d="M18 9v2c0 .6-.4 1-1 1H7c-.6 0-1-.4-1-1V9"/><path d="M12 12v3"/>"#
);
lucide!(
    SUN,
    "sun",
    2,
    r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/>"#
);
lucide!(
    MOON,
    "moon",
    2,
    r#"<path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/>"#
);
lucide!(
    MONITOR,
    "monitor",
    2,
    r#"<rect width="20" height="14" x="2" y="3" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/>"#
);
lucide!(WIN_MINIMIZE, "win-minimize", 2.4, r#"<path d="M5 12h14"/>"#);
lucide!(
    WIN_MAXIMIZE,
    "win-maximize",
    2.4,
    r#"<rect x="5" y="5" width="14" height="14" rx="2"/>"#
);
lucide!(
    WIN_RESTORE,
    "win-restore",
    2.4,
    r#"<rect x="8" y="8" width="11" height="11" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/>"#
);
lucide!(
    WIN_CLOSE,
    "win-close",
    2.4,
    r#"<path d="M6 6l12 12"/><path d="M18 6L6 18"/>"#
);
