//! `system-monitor` 库入口：绑定 manifest、状态控制器与原生 UI 组件。

pub mod manifest;
pub mod state;
pub mod sys;
pub mod ui;

pub use manifest::Manifest;
use nsh_core::prelude::*;
use state::AppController;
use ui::AppShell;

#[native_module("system-monitor/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// 顶层应用根组件。
#[component]
pub fn App() -> impl IntoElement {
    let controller = AppController::new_live();
    AppShell::render_root(controller)
}
