//! 客户端装饰（CSD）：可拖动的标题栏（平台不画按钮时用交通灯按钮），以及拖动窗口边缘缩放的透明热区。

mod resize_edges;
mod title_bar;

use nsh_core::element::Registry;
pub use resize_edges::ResizeEdges;
pub use title_bar::{TitleBar, title_bar};

/// `nsh/csd` UI 集：标题栏与缩放边均为 Rust 组件，由 `nsh_platform_gpui` 宿主注册。
pub fn registry() -> Registry {
    Registry::ui_set("nsh/csd")
}
