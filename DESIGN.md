# System Monitor Design System

## Target & Visual Language

- **Framework**: Native Shell 0.8.1 (`nsh-core` / `nsh-base` / `nsh-platform-gpui` 0.8.1) + `nsh-manifest` + `nsh-csd`.
- **Target family**: Desktop (GPUI, default `1720×999`, minimum `840×560`). Linux/Wayland clients without server decorations render `nsh-csd::title_bar()` (`34pt`), `ResizeEdges::all()`, and a transparent host surface clipped to `Palette::radius()` (`8pt`) with a `1pt` `Palette::window_border(focused)` outline in normal mode (`Controls::modal_dialog` backdrop insets `1pt` and clips to the inner `7pt` radius; maximized/full-screen windows revert to square borderless edges); macOS uses native window chrome (`nsh-csd` gated behind `#[cfg(not(target_os = "macos"))]`).
- **Color source of truth**: `theme.json` (`light` and `dark` tokens), accessed strictly via `src/ui/palette.rs` (`nsh_base::theme()`). Presentation modules and feature views contain zero raw hex/rgba literals or palette classes.
- **Visual character («活泼但克制»)**:
  - Restrained cool-neutral canvas (`#f6f7f9` light / `#111419` dark) and crisp `1pt` hairline cards (`#ffffff` / `#181c23`) keep high-density telemetry calm during long monitoring sessions.
  - Lively Teal-Emerald primary accent (`#0d9488` light / `#2dd4bf` dark) drives active tabs, switches, sliders, and focus rings; semantic Cobalt (`bar-ok` / `chart-net-rx`), Amber (`warning`), and Coral (`destructive` / `bar-high`) communicate status without clutter; curated 12-color CPU core palette (`cpu-0`..`cpu-11`) distinguishes per-core curves cleanly in both appearances.
- **Typography & density**:
  - `Noto Sans CJK SC` / `Noto Sans` (`font-sans` from `theme.json`, bound on both `AppShell` and `Controls::modal_dialog` roots) across UI copy, telemetry legends, axis ticks, capacity bars, filesystem devices/directories, and table cells, paired with OpenType `.tabular_nums()` (`tnum`) via `Controls::numeric_text` so live numeric updates stay aligned without jitter; `font-mono` (`Cascadia Code` / `JetBrains Mono` via `Controls::mono_text`) is reserved for process command lines, open-file targets, and keyboard shortcuts.
  - Compact desktop control heights (`28–32pt`), `14–16pt` Lucide-style SVG icons, `28pt` body rows in `DataTable`, concentric radii derived from `theme().radius` (`8pt`).
- **Pointer, keyboard & accessibility contract**:
  - Default pointer cursor on application controls (`cursor-pointer` reserved for external links).
  - Icon-only buttons carry `.accessibility_label(...)` and `.tooltip(...)`.
  - Focusable controls show a `2pt` `Palette::ring()` outline on `.focus_visible(...)`.
  - Global desktop shortcuts: `Ctrl+,` opens Preferences, `Ctrl+R` refreshes immediately, `Ctrl+F` toggles search on Processes, `Ctrl+D` toggles dependency tree on Processes, `Ctrl+M` opens the selected process's memory maps, `Ctrl+O` opens its open files, `Alt+S` opens its CPU affinity, `Ctrl+K` force-stops the selected process, `Alt+Enter` opens its properties, `Ctrl+?` opens Shortcuts help, `Escape` closes active dialog / search bar. The process context menu labels carry no mnemonics (`属性`, not `属性(P)`) and every shortcut it shows is a real binding. Toolbar and Preferences labels keep GNOME's mnemonic letters (`刷新(R)`, `首选项(P)`) but are not wired to `Alt`; the toolbar's letters were checked against the real `Alt+` bindings so none of them collides with an actual shortcut.

## App `ui` Layer (`src/ui/`)

- `src/ui/palette.rs`: Semantic color, chart-token, filesystem-threshold, and radius accessors backed by `nsh_base::theme()`.
- `src/ui/motion.rs`: Shared motion tokens (`INSTANT_MS`, `FAST_MS`, `BASE_MS`, `PLOT_APPEAR_MS`, press/enter scales, semantic distances), `MotionSpec` builders, `PlotMotion` presets, and reduced-motion-safe helpers.
- `src/ui/icons.rs`: Unified 24×24 Lucide-style inline SVG icon set rendered via `nsh_core::prelude::svg(ImageSrc::svg_markup(...))`. Zero text glyphs or emoji used as UI icons.
- `src/ui/fonts.rs`: CSS `font-family` stack extraction from `Manifest` (`sans_stack`, `mono_stack`).
- `src/ui/controls.rs`: Styled wrappers over `nsh_base` (`ButtonVariant`, `ButtonSize`, `action_button`, `icon_button`, `toolbar_button`, `toolbar_trigger`, `segmented_tabs`, `segmented_tab`, `toggle_switch`, `step_number_input`, `styled_slider`, `text_field`, `collapsible_section`, `sortable_data_table`, `capacity_bar`, `action_menu`, `point_menu`, `menu_item`, `menu_radio_item`, `menu_checkbox_item`, `submenu_item`, `menu_separator`, `card_surface`, `section_title`, `kv_row`, `kv_block`, `property_section`, `dialog_footer`, `checkbox_row`, `badge`, `legend_swatch`). `action_menu` anchors to a toolbar trigger; `point_menu` is a controlled menu whose anchor is a zero-size view placed at the pointer, so the process right-click menu is drawn by the app with the same `popup_surface` / `popup_starting_style` / `popup_ending_style` tokens as the toolbar menu.
- `src/ui/shell.rs`: Top CSD title bar + main navigation toolbar + active tab surface + Toast stack + Dialog host + global shortcuts.
- `src/ui/rolling_chart.rs`: High-performance single-canvas rolling telemetry chart (`RollingChart`) that consolidates multi-series curves and scrolling vertical grid lines into one cached `CanvasView` per chart and scrolls via GPU view-level translation (`bind_translate_x`), avoiding per-frame CPU rasterization.
- `src/ui/resources.rs`: Resources view (CPU multi-core / stacked area `RollingChart` + compact legend, Memory & Swap `RollingChart` + mini `nsh_base::plot` donut gauges, Network rx/tx `RollingChart` + direction badges, Disk read/write collapsible section).
- `src/ui/processes.rs`: Processes view (collapsible search strip, virtualized `DataTable` with sort/tree indent, and a GNOME-aligned context menu on the right-clicked row: 属性 / 内存映射 / 打开的文件 / 改变优先级 (cascading `submenu_item`) / 设置亲和性 / 暂停 / 恢复 / 结束 / 强制停止, plus the bottom End Process & Properties action bar). `DataTable` owns the context-menu listener (`nsh-core` keeps one listener per context menu), so an outer `ContextMenu` never hears the secondary click; the handler instead records the locked row identity and the pointer position, and the app's own `Controls::point_menu` — same tokens and motion as the toolbar menu — opens at that point. Closing it also clears the table's menu target so the row highlight does not linger.
- `src/ui/filesystems.rs`: File Systems view (virtualized `DataTable` with mount device/dir/type/size columns and inline `capacity_bar`).
- `src/ui/dialogs.rs`: Preferences (`Resources` / `Processes` / `File Systems` tabs), Process Properties (详细信息 / 状态 / 使用情况 / 进程信息 sections with a terminate/force-stop footer), Memory Maps, Open Files, Set Affinity, Custom Priority, Confirm End/Kill `AlertDialog`, Search Open Files, Keyboard Shortcuts, and About dialogs.

## Motion Inventory

All motion uses native NSH primitives (`transition_*`, `MotionSpec`, `Tabs` native spring, `Collapsible` reveal spring, `PlotMotion`, `ModalAnimation`, `ToastMotion::sonner()`). Under `reduce_motion()` all durations collapse to `0ms`, scales/offsets rest immediately, `Collapsible` swaps without spring reveal, `PlotMotion` disables appear/update/enter/exit interpolation, and `layout_update` skips `LayoutAnimation`.

| Surface | State Change | Tool & Tokens | Reduced Motion |
| --- | --- | --- | --- |
| `Controls::action_button` / `icon_button` / `toolbar_button` | Hover tint, press scale (`0.97` / `0.95`), disabled fade | `transition_all()`, `FAST_MS` 180ms, soft-settle `(0.22, 1.0, 0.36, 1.0)` | Static opacity wash, no scale |
| `Controls::segmented_tabs` | Active indicator slides across `资源`/`进程`/`文件系统` and Preferences tabs | `nsh_base::tabs()` native spring (`280ms`, damping `0.85`); tab label color `INSTANT_MS` 120ms | Instant jump |
| `AppShell` main view switch | Switching between `资源` / `进程` / `文件系统` | `MotionTokens::fading_in()` (`BASE_MS` 240ms opacity ease-out) | Instant swap |
| `Controls::collapsible_section` | Expanding/collapsing CPU, Memory, Network, Disk cards | `nsh_base::collapsible().reveal(true)` native layout spring (`180ms` critically damped) + chevron rotation `FAST_MS` 180ms | Instant expand/collapse & chevron angle |
| `ResourcesView` time-series charts (`RollingChart`) | Continuous left-scroll of consolidated single-canvas curves & vertical grid via GPU view translation (`bind_translate_x`), hover cross-line & tooltip | `MotionTokens::scroll_timing_ms` (`interval*980ms Linear`) on `AnimatedValue` + `overflow_hidden()` viewport clip; pointer cross-line tracks 1:1 with zero easing | Instant snap per sample (`slide_x = 0`) |
| `ResourcesView` Memory/Swap donut gauges | Initial appearance sweep (no per-second micro-tween) | `nsh_base::plot::pie()` + `MotionTokens::gauge_plot()` (`appear: PLOT_APPEAR_MS 420ms`) | Instant appear |
| `ProcessesView` search strip | User toggles `Ctrl+F` / search icon | `MotionTokens::layout_update` (`BASE_MS` 240ms ease-in-out) + `entering(DISTANCE_XS)` (`4pt` rise + fade) | Instant show/hide |
| `Controls::toggle_switch` | Track color + thumb slide in Preferences | `transition_colors()` + `transition_transform()`, `FAST_MS` 180ms ease-out | Instant thumb jump |
| `Controls::styled_slider` | Thumb hover/drag feedback | `transition_all()`, `INSTANT_MS` 120ms; drag tracks pointer 1:1 | Instant |
| `Controls::capacity_bar` | Filesystem usage bar width & threshold tone | `nsh_base::progress()` indicator `transition_all()` `FAST_MS` 180ms ease-out | Instant width/color |
| `Controls::sortable_data_table` headers | Hover tint and active press wash across full header cell, plus sorted label/chevron color transition | `transition_colors()`, `INSTANT_MS` 120ms ease-out (`Palette::active_item` hover, `Palette::border` active) | Instant color swap (`0ms`) |
| `Controls::action_menu` / `Controls::point_menu` | Toolbar menu open/close, and the process right-click menu opening at the pointer with its cascading 改变优先级 `Submenu` | Popup starting/ending looks shared by both (`0.97` scale + `4pt` rise + fade, enter `FAST_MS` 180ms, exit `INSTANT_MS` 120ms); `nsh_base` owns the submenu cascade, keyboard navigation and typeahead | Instant appear/dismiss |
| `DialogHost` | Preferences / Properties / Memory Maps / Open Files / Set Affinity / Custom Priority / Confirm Kill / Shortcuts / About | Native `ModalAnimation::Fade` + `dialog_entering` (`BASE_MS` 240ms, `10pt` rise, `0.97→1` scale) | Native `None`, no card motion |
| Process detail dialogs (Properties / Memory Maps / Open Files / Set Affinity) | Data arrives asynchronously: the count line reads `正在读取…` until the read settles, then shows the real total. The map/file rows render in a `virtual_list` (only rows in view exist), so no count is truncated | No motion on the text swap (dense data, updates once); the empty state appears only after the read settles | Same (no motion) |
| `AppShell::toast_host` | Error / info notification toast enters, stacks, exits | `toast_stack()` + `ToastMotion::sonner()` + `FAST_MS` 180ms | Instant appear/dismiss |
| Live table cells & numeric counters | High-frequency telemetry updates every 1–5s | No animation on text/numbers (prevents shimmer/flicker) | Same |

## Finishing Checklist Verification

Verified against `cargo check --all-targets`, `cargo clippy --all-targets`, `cargo test`, and `nsh_testing::Headless` interaction flows (see delivery notes for headless vs live compositor visual verification boundaries).
