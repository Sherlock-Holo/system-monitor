//! `system-monitor` 桌面二进制入口：注册 `nsh-base`、非 macOS 下的 `nsh-csd` 与本地应用模块并启动 GPUI 宿主。

#[cfg(not(target_os = "linux"))]
use std::process;
use std::process::ExitCode;

use nsh_platform_gpui::{AppOptions, AppSource};
use system_monitor::Manifest;
#[cfg(not(target_os = "linux"))]
use system_monitor::ui::shell::HostExit;

fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    nsh_platform_gpui::set_ui_sets(vec![
        nsh_base::registry(),
        #[cfg(not(target_os = "macos"))]
        nsh_csd::registry(),
        system_monitor::registry(),
    ]);

    let options = AppOptions {
        title: Manifest::window_title().to_owned(),
        app_id: Manifest::app_id().to_owned(),
        size: Manifest::window_size(),
        appearance: Manifest::appearance(),
        transparent: cfg!(target_os = "linux"),
        ..AppOptions::default()
    };

    #[cfg(not(target_os = "linux"))]
    let options = AppOptions {
        context: options.context.with(HostExit::new(|| process::exit(0))),
        ..options
    };

    nsh_platform_gpui::run_app(AppSource::Rust(Manifest::root()), options)
}
