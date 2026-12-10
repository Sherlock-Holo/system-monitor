//! 桌面端根壳体：顶部 CSD 标题栏 + 主导航工具栏（搜索、资源/进程/文件系统 Tabs、主菜单）+ 页面内容 + Toast 栈 + 弹窗宿主。

use std::time::Duration;

use nsh_base::{Anchor, ToastManager, ToastMotion, ToastOptions, ToastStackState};
#[cfg(not(target_os = "linux"))]
use nsh_core::desktop::QuitMode;
#[cfg(target_os = "linux")]
use nsh_core::desktop::WindowMode;
use nsh_core::element::desktop;
use nsh_core::prelude::*;
use nsh_core::time;
#[cfg(not(target_os = "macos"))]
use nsh_csd::{ResizeEdges, title_bar};

use super::controls::{ButtonVariant, Controls};
use super::dialogs::DialogHost;
use super::filesystems::FileSystemsView;
use super::fonts::Fonts;
use super::icons::IconKind;
use super::motion::MotionTokens;
use super::palette::Palette;
use super::processes::ProcessesView;
use super::resources::ResourcesView;
use crate::Manifest;
use crate::state::{ActiveDialog, AppController, MainTab, ToastMessage, ToastTone};
use crate::sys::{ProcessFilter, ProcessSignal};

/// 非 Linux 宿主进程退出钩子。
#[cfg(not(target_os = "linux"))]
pub struct HostExit(Box<dyn Fn() + Send + Sync>);

#[cfg(not(target_os = "linux"))]
impl HostExit {
    pub fn new(exit: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Box::new(exit))
    }

    pub(crate) fn trigger(&self) {
        (self.0)();
    }
}

/// 桌面端根壳体。
pub struct AppShell;

impl AppShell {
    #[cfg(target_os = "linux")]
    pub fn render_root(controller: AppController) -> AnyElement {
        Self::render(controller).into_element()
    }

    #[cfg(not(target_os = "linux"))]
    pub fn render_root(controller: AppController) -> AnyElement {
        desktop::set_quit_mode(QuitMode::LastWindowClosed);
        let host_exit = engine_context::<HostExit>();

        desktop::on_last_window_closed(move || {
            if let Some(exit) = &host_exit {
                exit.trigger();
            }
        });

        desktop::window()
            .id("main")
            .content(move || Self::render(controller.clone()))
            .into_element()
    }

    pub fn render(controller: AppController) -> impl IntoElement {
        Self::register_shortcuts(controller.clone());

        let mut shell = view()
            .flex_1()
            .relative()
            .flex_col()
            .bg(Palette::canvas)
            .text_color(Palette::ink);

        #[cfg(target_os = "linux")]
        {
            let window = desktop::current_window();
            let normal_window = computed({
                let window = window.clone();

                move || {
                    window
                        .state()
                        .is_none_or(|state| state.mode == WindowMode::Normal)
                }
            });
            let focused_window = computed(move || window.state().is_none_or(|state| state.focused));

            shell = shell
                .test_id("linux-window-chrome")
                .overflow_hidden()
                .rounded(move || {
                    if normal_window.get() {
                        Palette::radius()
                    } else {
                        px(0.0)
                    }
                })
                .border(move || px(if normal_window.get() { 1.0 } else { 0.0 }))
                .border_color(move || {
                    if normal_window.get() {
                        Palette::window_border(focused_window.get())
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .transition_colors()
                .duration(move || MotionTokens::duration_ms(MotionTokens::INSTANT_MS))
                .ease_out();
        }

        if let Some(font_sans) = Fonts::sans_stack() {
            shell = shell.font_family(font_sans);
        }

        #[cfg(not(target_os = "macos"))]
        {
            shell = shell.child(title_bar().height(px(34.0)).title(Manifest::window_title()));
        }

        let shell = shell
            .child(Self::header_bar(controller.clone()))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .relative()
                    .p_safe_area()
                    .child(Self::main_body(controller.clone()))
                    .child(Self::toast_host(controller.clone())),
            )
            .child(DialogHost::render(controller));

        #[cfg(not(target_os = "macos"))]
        let shell = shell.children(ResizeEdges::all());

        shell
    }

    fn header_bar(controller: AppController) -> impl IntoElement {
        let c_search = controller.clone();
        let c_search_vis = controller.clone();
        let c_search_sel = controller.clone();
        let c_tab_res = controller.clone();
        let c_tab_proc = controller.clone();
        let c_tab_fs = controller.clone();

        let search_btn = when(
            move || c_search_vis.active_tab.get() == MainTab::Processes,
            move || {
                let c_sel = c_search_sel.clone();
                let c_press = c_search.clone();
                Controls::toolbar_icon_toggle(
                    IconKind::Search,
                    "搜索进程",
                    "搜索进程 (Ctrl+F)",
                    move || c_sel.process_search_open.get(),
                    move || {
                        MotionTokens::layout_update(|| c_press.toggle_process_search());
                    },
                )
            },
        );

        let nav_tabs = Controls::segmented_tabs("主视图切换")
            .child(Controls::segmented_tab(
                Some(IconKind::Activity),
                MainTab::Resources.label(),
                px(13.0),
                {
                    let c = c_tab_res.clone();
                    move || c.active_tab.get() == MainTab::Resources
                },
                move || c_tab_res.set_tab(MainTab::Resources),
            ))
            .child(Controls::segmented_tab(
                Some(IconKind::Cpu),
                MainTab::Processes.label(),
                px(13.0),
                {
                    let c = c_tab_proc.clone();
                    move || c.active_tab.get() == MainTab::Processes
                },
                move || c_tab_proc.set_tab(MainTab::Processes),
            ))
            .child(Controls::segmented_tab(
                Some(IconKind::HardDrive),
                MainTab::FileSystems.label(),
                px(13.0),
                {
                    let c = c_tab_fs.clone();
                    move || c.active_tab.get() == MainTab::FileSystems
                },
                move || c_tab_fs.set_tab(MainTab::FileSystems),
            ));

        view()
            .w_full()
            .h(px(46.0))
            .flex_shrink_0()
            .flex_row()
            .items_center()
            .justify_between()
            .px_3()
            .bg(Palette::surface)
            .border_b_1()
            .border_color(Palette::border)
            .child(
                view()
                    .w(px(120.0))
                    .flex_row()
                    .items_center()
                    .child(search_btn),
            )
            .child(nav_tabs)
            .child(
                view()
                    .w(px(120.0))
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_1p5()
                    .child(Self::main_menu(controller)),
            )
    }

    fn main_menu(controller: AppController) -> impl IntoElement {
        let c_ref = controller.clone();
        let c_act = controller.clone();
        let c_act_chk = controller.clone();
        let c_all = controller.clone();
        let c_all_chk = controller.clone();
        let c_mine = controller.clone();
        let c_mine_chk = controller.clone();
        let c_dep = controller.clone();
        let c_dep_chk = controller.clone();
        let c_open_files = controller.clone();
        let c_prefs = controller.clone();
        let c_keys = controller.clone();
        let c_about = controller;

        let trigger = Controls::toolbar_trigger(IconKind::MoreVertical, "主菜单", "主菜单");

        Controls::action_menu(trigger)
            .child(Controls::menu_item(
                Some(IconKind::Refresh),
                "刷新(R)",
                Some("Ctrl+R"),
                false,
                move || c_ref.refresh_all_now(),
            ))
            .child(Controls::menu_separator())
            .child(Controls::menu_radio_item(
                "活动的进程(T)",
                move || c_act_chk.process_filter.get() == ProcessFilter::Active,
                move || c_act.process_filter.set(ProcessFilter::Active),
            ))
            .child(Controls::menu_radio_item(
                "全部进程(C)",
                move || c_all_chk.process_filter.get() == ProcessFilter::All,
                move || c_all.process_filter.set(ProcessFilter::All),
            ))
            .child(Controls::menu_radio_item(
                "我的进程(M)",
                move || c_mine_chk.process_filter.get() == ProcessFilter::Mine,
                move || c_mine.process_filter.set(ProcessFilter::Mine),
            ))
            .child(Controls::menu_separator())
            .child(Controls::menu_checkbox_item(
                "显示依赖关系(D)",
                Some("Ctrl+D"),
                move || c_dep_chk.show_dependencies.get(),
                move || c_dep.show_dependencies.update(|v| *v = !*v),
            ))
            .child(Controls::menu_separator())
            .child(Controls::menu_item(
                Some(IconKind::FileSearch),
                "搜索打开的文件(O)",
                None,
                false,
                move || {
                    c_open_files
                        .active_dialog
                        .set(Some(ActiveDialog::SearchOpenFiles));
                },
            ))
            .child(Controls::menu_item(
                Some(IconKind::SlidersHorizontal),
                "首选项(P)",
                Some("Ctrl+,"),
                false,
                move || {
                    let tab = c_prefs.active_tab.get_untracked().to_preferences_tab();

                    c_prefs
                        .active_dialog
                        .set(Some(ActiveDialog::Preferences(tab)));
                },
            ))
            .child(Controls::menu_item(
                Some(IconKind::Keyboard),
                "键盘快捷键(K)",
                Some("Ctrl+?"),
                false,
                move || {
                    c_keys.active_dialog.set(Some(ActiveDialog::Shortcuts));
                },
            ))
            .child(Controls::menu_item(
                Some(IconKind::Info),
                "关于系统监视器(A)",
                None,
                false,
                move || {
                    c_about.active_dialog.set(Some(ActiveDialog::About));
                },
            ))
    }

    fn main_body(controller: AppController) -> impl IntoElement {
        let key_sig = computed({
            let controller = controller.clone();
            move || controller.active_tab.get()
        });

        each(
            move || vec![key_sig.get()],
            |tab| *tab,
            move |tab, _| {
                let fade = MotionTokens::fading_in();
                let inner = match tab.get_untracked() {
                    MainTab::Resources => ResourcesView::render(controller.clone()).into_element(),

                    MainTab::Processes => ProcessesView::render(controller.clone()).into_element(),

                    MainTab::FileSystems => {
                        FileSystemsView::render(controller.clone()).into_element()
                    }
                };

                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .bind_motion(&fade)
                    .child(inner)
            },
        )
    }

    fn register_shortcuts(controller: AppController) {
        let c_prefs = controller.clone();
        on_key("mod+,", move |_| {
            let tab = c_prefs.active_tab.get_untracked().to_preferences_tab();

            c_prefs
                .active_dialog
                .set(Some(ActiveDialog::Preferences(tab)));
        });

        let c_refresh = controller.clone();
        on_key("mod+r", move |_| {
            c_refresh.refresh_all_now();
        });

        let c_search = controller.clone();
        on_key("mod+f", move |_| {
            if c_search.active_tab.get_untracked() == MainTab::Processes {
                MotionTokens::layout_update(|| c_search.toggle_process_search());
            }
        });

        let c_dep = controller.clone();
        on_key("mod+d", move |_| {
            if c_dep.active_tab.get_untracked() == MainTab::Processes {
                c_dep.show_dependencies.update(|v| *v = !*v);
            }
        });

        let c_keys = controller.clone();
        on_key("mod+shift+/", move |_| {
            c_keys.active_dialog.set(Some(ActiveDialog::Shortcuts));
        });

        let c_del = controller.clone();
        on_key("delete", move |_| {
            if c_del.active_dialog.get_untracked().is_none()
                && c_del.active_tab.get_untracked() == MainTab::Processes
                && let Some(id) = c_del.selected_process.get_untracked()
            {
                c_del.request_process_signal(id, ProcessSignal::Term);
            }
        });

        let c_prop = controller.clone();
        on_key("alt+enter", move |_| {
            if c_prop.active_dialog.get_untracked().is_none()
                && c_prop.active_tab.get_untracked() == MainTab::Processes
                && let Some(id) = c_prop.selected_process.get_untracked()
            {
                c_prop.open_process_properties(id);
            }
        });

        let c_maps = controller.clone();
        on_key("mod+m", move |_| {
            if c_maps.active_dialog.get_untracked().is_none()
                && c_maps.active_tab.get_untracked() == MainTab::Processes
                && let Some(id) = c_maps.selected_process.get_untracked()
            {
                c_maps.open_memory_maps(id);
            }
        });

        let c_files = controller.clone();
        on_key("mod+o", move |_| {
            if c_files.active_dialog.get_untracked().is_none()
                && c_files.active_tab.get_untracked() == MainTab::Processes
                && let Some(id) = c_files.selected_process.get_untracked()
            {
                c_files.open_process_files(id);
            }
        });

        let c_affinity = controller.clone();
        on_key("alt+s", move |_| {
            if c_affinity.active_dialog.get_untracked().is_none()
                && c_affinity.active_tab.get_untracked() == MainTab::Processes
                && let Some(id) = c_affinity.selected_process.get_untracked()
            {
                c_affinity.open_set_affinity(id);
            }
        });

        let c_kill = controller.clone();
        on_key("mod+k", move |_| {
            if c_kill.active_dialog.get_untracked().is_none()
                && c_kill.active_tab.get_untracked() == MainTab::Processes
                && let Some(id) = c_kill.selected_process.get_untracked()
            {
                c_kill.request_process_signal(id, ProcessSignal::Kill);
            }
        });

        let c_esc = controller;
        on_key_with(
            "escape",
            KeyOptions {
                pass_through: true,
                ..KeyOptions::default()
            },
            move |_| {
                if c_esc.active_dialog.get_untracked().is_none()
                    && c_esc.process_search_open.get_untracked()
                {
                    MotionTokens::layout_update(|| c_esc.toggle_process_search());
                }
            },
        );
    }

    fn toast_host(controller: AppController) -> impl IntoElement {
        let manager = stored(ToastManager::<u64, ToastMessage>::new(ToastMotion::sonner()));
        let stack_state = ToastStackState::new();
        let shown = signal(Vec::new());
        let next_id = stored(1_u64);

        let sync = move || {
            shown.set(manager.with(|m| {
                m.visible(3)
                    .map(|(id, msg, status)| (*id, msg.clone(), status))
                    .collect::<Vec<_>>()
            }));
        };

        effect({
            let controller = controller.clone();
            move || {
                let Some(msg) = controller.toast.get() else {
                    return;
                };

                let id = next_id.with(|n| {
                    let cur = *n;
                    *n = cur.wrapping_add(1);
                    cur
                });

                manager.with(|m| {
                    m.push(
                        id,
                        msg,
                        ToastOptions::timeout(Some(Duration::from_secs(4))),
                        time::now(),
                    );
                });
                sync();
            }
        });

        set_interval(Duration::from_millis(50), move || {
            if manager.with(|m| m.advance(time::now(), stack_state.is_expanded()).changed) {
                sync();
            }
        });

        nsh_base::toast_stack()
            .placement(Anchor::TopRight)
            .state(stack_state)
            .absolute()
            .top_3()
            .right_4()
            .w(px(340.0))
            .child(each(
                shown,
                |(id, _, _)| *id,
                move |item, _| {
                    let c_close = controller.clone();
                    let tone_border = item;
                    let tone_icon = item;
                    let text_item = item;

                    nsh_base::toast()
                        .transition_status(move || item.get().2)
                        .accessibility_label(move || Some(SharedString::from(item.get().1.text)))
                        .on_dismiss_request(move || {
                            let id = item.get_untracked().0;
                            manager.with(|m| m.dismiss(&id, time::now()));
                            sync();
                            c_close.clear_toast();
                        })
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2p5()
                        .px_3p5()
                        .py_2p5()
                        .rounded(Palette::radius)
                        .bg(Palette::popover)
                        .border_1()
                        .border_color(move || match tone_border.get().1.tone {
                            ToastTone::Error => Palette::danger(),

                            ToastTone::Warning => Palette::warning(),

                            ToastTone::Info => Palette::border_strong(),
                        })
                        .shadow_lg()
                        .transition_all()
                        .duration(move || MotionTokens::duration_ms(MotionTokens::FAST_MS))
                        .starting_class("opacity-0 translate-y-2")
                        .ending_class("opacity-0 scale-95")
                        .child(IconKind::AlertCircle.render(px(16.0), move || {
                            match tone_icon.get().1.tone {
                                ToastTone::Error => Palette::danger(),

                                ToastTone::Warning => Palette::warning(),

                                ToastTone::Info => Palette::primary(),
                            }
                        }))
                        .child(
                            text(move || text_item.get().1.text)
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(12.5))
                                .text_color(Palette::ink),
                        )
                        .child(Controls::icon_button(
                            IconKind::Close,
                            "关闭通知",
                            "关闭",
                            px(13.0),
                            px(24.0),
                            ButtonVariant::Ghost,
                            move || {
                                let id = item.get_untracked().0;
                                manager.with(|m| m.dismiss(&id, time::now()));
                                sync();
                            },
                        ))
                },
            ))
    }
}
