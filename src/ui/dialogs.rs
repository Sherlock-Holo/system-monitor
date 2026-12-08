//! 全局模态弹窗宿主：
//! - 首选项（外观主题 + 资源/进程/文件系统设置，对齐图 6/7/8）
//! - 危险进程信号二次确认 `AlertDialog`
//! - 进程属性详情
//! - 搜索打开的文件
//! - 键盘快捷键与关于

use nsh_core::prelude::*;

use super::controls::{ButtonSize, ButtonVariant, Controls, KvValueStyle};
use super::icons::IconKind;
use super::palette::Palette;
use crate::state::{ActiveDialog, AppController, PreferencesTab, ThemeMode};
use crate::sys::{ProcessEntry, ProcessIdentity, ProcessSignal, TelemetryFormat};

/// 弹窗宿主。
pub struct DialogHost;

impl DialogHost {
    pub fn render(controller: AppController) -> impl IntoElement {
        when(
            {
                let controller = controller.clone();
                move || controller.active_dialog.get().is_some()
            },
            move || Self::modal_shell(controller.clone()),
        )
    }

    fn modal_shell(controller: AppController) -> impl IntoElement {
        let c_cancel = controller.clone();
        let c_role = controller.clone();
        let c_label = controller.clone();
        let c_width = controller.clone();

        Controls::modal_dialog(
            move || match c_label.active_dialog.get() {
                Some(ActiveDialog::Preferences(_)) => SharedString::from("首选项"),

                Some(ActiveDialog::ConfirmSignal { .. }) => SharedString::from("确认进程操作"),

                Some(ActiveDialog::ProcessProperties(_)) => SharedString::from("进程属性"),

                Some(ActiveDialog::SearchOpenFiles) => SharedString::from("搜索打开的文件"),

                Some(ActiveDialog::Shortcuts) => SharedString::from("键盘快捷键"),

                Some(ActiveDialog::About) => SharedString::from("关于系统监视器"),

                None => SharedString::default(),
            },
            move || {
                if matches!(
                    c_role.active_dialog.get(),
                    Some(ActiveDialog::ConfirmSignal { .. })
                ) {
                    AccessibilityRole::AlertDialog
                } else {
                    AccessibilityRole::Dialog
                }
            },
            move || match c_width.active_dialog.get() {
                Some(ActiveDialog::Preferences(_)) | Some(ActiveDialog::SearchOpenFiles) => {
                    px(560.0)
                }

                _ => px(460.0),
            },
            move || c_cancel.active_dialog.set(None),
            Self::dialog_body(controller),
        )
    }

    fn dialog_body(controller: AppController) -> impl IntoElement {
        let key_sig = computed({
            let controller = controller.clone();
            move || match controller.active_dialog.get() {
                // 首选项三个子页签共享同一个头部 Tabs 容器，保持指示器弹簧动画不断裂。
                Some(ActiveDialog::Preferences(_)) => "prefs".to_owned(),

                Some(ActiveDialog::ConfirmSignal {
                    identity, signal, ..
                }) => {
                    format!("confirm:{}:{}", identity.pid, signal.label())
                }

                Some(ActiveDialog::ProcessProperties(id)) => format!("prop:{}", id.pid),

                Some(ActiveDialog::SearchOpenFiles) => "open-files".to_owned(),

                Some(ActiveDialog::Shortcuts) => "shortcuts".to_owned(),

                Some(ActiveDialog::About) => "about".to_owned(),

                None => "none".to_owned(),
            }
        });

        each(
            move || vec![key_sig.get()],
            |k| k.clone(),
            move |_, _| match controller.active_dialog.get_untracked() {
                Some(ActiveDialog::Preferences(_)) => {
                    Self::preferences_dialog(controller.clone()).into_element()
                }

                Some(ActiveDialog::ConfirmSignal {
                    identity,
                    name,
                    signal,
                }) => Self::confirm_signal_dialog(controller.clone(), identity, name, signal)
                    .into_element(),

                Some(ActiveDialog::ProcessProperties(id)) => {
                    Self::properties_dialog(controller.clone(), id).into_element()
                }

                Some(ActiveDialog::SearchOpenFiles) => {
                    Self::search_open_files_dialog(controller.clone()).into_element()
                }

                Some(ActiveDialog::Shortcuts) => {
                    Self::shortcuts_dialog(controller.clone()).into_element()
                }

                Some(ActiveDialog::About) => Self::about_dialog(controller.clone()).into_element(),

                None => view().into_element(),
            },
        )
    }

    fn dialog_header(
        controller: AppController,
        title: &'static str,
        center_tabs: Option<AnyElement>,
    ) -> impl IntoElement {
        let close_btn = Controls::icon_button(
            IconKind::Close,
            "关闭对话框",
            "关闭",
            px(15.0),
            px(28.0),
            ButtonVariant::Ghost,
            move || controller.active_dialog.set(None),
        );

        view()
            .w_full()
            .flex_row()
            .items_center()
            .justify_between()
            .px_4()
            .py_3()
            .bg(Palette::surface)
            .border_b_1()
            .border_color(Palette::border)
            .child(match center_tabs {
                Some(tabs) => view()
                    .flex_1()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(Controls::section_title(title, px(14.5)))
                    .child(tabs)
                    .into_element(),

                None => Controls::section_title(title, px(14.5)).into_element(),
            })
            .child(close_btn)
    }

    fn preferences_dialog(controller: AppController) -> impl IntoElement {
        let c_res = controller.clone();
        let c_proc = controller.clone();
        let c_fs = controller.clone();
        let c_sel_res = controller.clone();
        let c_sel_proc = controller.clone();
        let c_sel_fs = controller.clone();
        let c_body = controller.clone();

        let current_tab = move || match controller.active_dialog.get() {
            Some(ActiveDialog::Preferences(tab)) => tab,

            _ => PreferencesTab::Resources,
        };

        let tabs = Controls::segmented_tabs("首选项分类")
            .child(Controls::segmented_tab(
                Some(IconKind::Activity),
                PreferencesTab::Resources.label(),
                px(12.5),
                move || {
                    matches!(
                        c_sel_res.active_dialog.get(),
                        Some(ActiveDialog::Preferences(PreferencesTab::Resources))
                    )
                },
                move || {
                    c_res
                        .active_dialog
                        .set(Some(ActiveDialog::Preferences(PreferencesTab::Resources)));
                },
            ))
            .child(Controls::segmented_tab(
                Some(IconKind::Cpu),
                PreferencesTab::Processes.label(),
                px(12.5),
                move || {
                    matches!(
                        c_sel_proc.active_dialog.get(),
                        Some(ActiveDialog::Preferences(PreferencesTab::Processes))
                    )
                },
                move || {
                    c_proc
                        .active_dialog
                        .set(Some(ActiveDialog::Preferences(PreferencesTab::Processes)));
                },
            ))
            .child(Controls::segmented_tab(
                Some(IconKind::HardDrive),
                PreferencesTab::FileSystems.label(),
                px(12.5),
                move || {
                    matches!(
                        c_sel_fs.active_dialog.get(),
                        Some(ActiveDialog::Preferences(PreferencesTab::FileSystems))
                    )
                },
                move || {
                    c_fs.active_dialog
                        .set(Some(ActiveDialog::Preferences(PreferencesTab::FileSystems)));
                },
            ));

        view()
            .w_full()
            .flex_col()
            .child(Self::dialog_header(
                controller,
                "首选项",
                Some(tabs.into_element()),
            ))
            .child(scroll().w_full().max_h(px(490.0)).p_4().child(
                view().w_full().flex_col().gap_3p5().child(each(
                    move || vec![current_tab()],
                    |t| *t,
                    move |tab, _| match tab.get_untracked() {
                        PreferencesTab::Resources => {
                            Self::prefs_resources_body(c_body.clone()).into_element()
                        }

                        PreferencesTab::Processes => {
                            Self::prefs_processes_body(c_body.clone()).into_element()
                        }

                        PreferencesTab::FileSystems => {
                            Self::prefs_filesystems_body(c_body.clone()).into_element()
                        }
                    },
                )),
            ))
    }

    fn prefs_group(title: &'static str, rows: Vec<AnyElement>) -> impl IntoElement {
        let mut card = Controls::card_surface()
            .w_full()
            .flex_col()
            .overflow_hidden();
        let count = rows.len();

        for (idx, row) in rows.into_iter().enumerate() {
            card = card.child(row);
            if idx + 1 < count {
                card = card.child(view().w_full().h(px(1.0)).bg(Palette::border));
            }
        }

        view()
            .w_full()
            .flex_col()
            .gap_1p5()
            .child(
                text(title)
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(Palette::ink_muted)
                    .px_1(),
            )
            .child(card)
    }

    fn prefs_resources_body(controller: AppController) -> impl IntoElement {
        let c_theme = controller.clone();
        let theme_tabs = Controls::segmented_tabs("主题外观")
            .child(Controls::segmented_tab(
                Some(IconKind::Monitor),
                ThemeMode::System.label(),
                px(11.5),
                {
                    let c = c_theme.clone();
                    move || c.prefs.with(|p| p.theme == ThemeMode::System)
                },
                {
                    let c = c_theme.clone();
                    move || c.set_theme(ThemeMode::System)
                },
            ))
            .child(Controls::segmented_tab(
                Some(IconKind::Sun),
                ThemeMode::Light.label(),
                px(11.5),
                {
                    let c = c_theme.clone();
                    move || c.prefs.with(|p| p.theme == ThemeMode::Light)
                },
                {
                    let c = c_theme.clone();
                    move || c.set_theme(ThemeMode::Light)
                },
            ))
            .child(Controls::segmented_tab(
                Some(IconKind::Moon),
                ThemeMode::Dark.label(),
                px(11.5),
                {
                    let c = c_theme.clone();
                    move || c.prefs.with(|p| p.theme == ThemeMode::Dark)
                },
                move || c_theme.set_theme(ThemeMode::Dark),
            ));

        let c_int_get = controller.clone();
        let c_int_set = controller.clone();
        let c_pts_get = controller.clone();
        let c_pts_set = controller.clone();
        let c_pts_lbl = controller.clone();
        let c_smooth_g = controller.clone();
        let c_smooth_s = controller.clone();
        let c_stack_g = controller.clone();
        let c_stack_s = controller.clone();
        let c_iec_g = controller.clone();
        let c_iec_s = controller.clone();
        let c_log_g = controller.clone();
        let c_log_s = controller.clone();
        let c_bits_g = controller.clone();
        let c_bits_s = controller;

        view()
            .w_full()
            .flex_col()
            .gap_3p5()
            .child(Self::prefs_group(
                "常规",
                vec![
                    Controls::preference_row("界面外观", Some("支持浅色与深色模式"), theme_tabs)
                        .into_element(),
                    Controls::preference_row(
                        "更新间隔秒数(U)",
                        None,
                        Controls::step_number_input(
                            "资源更新间隔秒数",
                            0.25,
                            10.0,
                            0.25,
                            move || Some(c_int_get.prefs.with(|p| p.resources_interval_secs)),
                            move |v| c_int_set.prefs.update(|p| p.resources_interval_secs = v),
                        ),
                    )
                    .into_element(),
                    Controls::preference_row(
                        "图表数据点数(C)",
                        None,
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2p5()
                            .child(Controls::styled_slider(
                                "图表数据点数",
                                20.0,
                                180.0,
                                10.0,
                                move || Some(c_pts_get.prefs.with(|p| p.chart_points as f64)),
                                move |v| {
                                    let pts = (v.round() as usize).clamp(20, 180);
                                    c_pts_set.prefs.update(|p| p.chart_points = pts);
                                    c_pts_set.sample_resources_now();
                                },
                            ))
                            .child(
                                Controls::numeric_text(
                                    move || format!("{}", c_pts_lbl.prefs.with(|p| p.chart_points)),
                                    px(12.5),
                                )
                                .w(px(30.0))
                                .text_right(),
                            ),
                    )
                    .into_element(),
                    Controls::preference_row(
                        "用平滑曲线图样式绘制图表(M)",
                        None,
                        Controls::toggle_switch(
                            "平滑曲线样式",
                            move || c_smooth_g.prefs.with(|p| p.smooth_curves),
                            move |v| c_smooth_s.prefs.update(|p| p.smooth_curves = v),
                        ),
                    )
                    .into_element(),
                ],
            ))
            .child(Self::prefs_group(
                "CPU",
                vec![
                    Controls::preference_row(
                        "以堆积面积图样式绘制 CPU 图表(D)",
                        None,
                        Controls::toggle_switch(
                            "CPU 堆积面积图",
                            move || c_stack_g.prefs.with(|p| p.cpu_stacked_area),
                            move |v| c_stack_s.prefs.update(|p| p.cpu_stacked_area = v),
                        ),
                    )
                    .into_element(),
                ],
            ))
            .child(Self::prefs_group(
                "内存和交换空间",
                vec![
                    Controls::preference_row(
                        "以 IEC 标准显示内存和交换空间",
                        Some("使用 1024 进制单位（GiB / MiB）"),
                        Controls::toggle_switch(
                            "IEC 内存单位",
                            move || c_iec_g.prefs.with(|p| p.resources_iec),
                            move |v| c_iec_s.prefs.update(|p| p.resources_iec = v),
                        ),
                    )
                    .into_element(),
                    Controls::preference_row(
                        "以对数尺度显示内存",
                        None,
                        Controls::toggle_switch(
                            "内存对数尺度",
                            move || c_log_g.prefs.with(|p| p.memory_logarithmic),
                            move |v| c_log_s.prefs.update(|p| p.memory_logarithmic = v),
                        ),
                    )
                    .into_element(),
                ],
            ))
            .child(Self::prefs_group(
                "网络",
                vec![
                    Controls::preference_row(
                        "以比特为单位显示网络速度(S)",
                        None,
                        Controls::toggle_switch(
                            "以比特为单位显示网络速度",
                            move || c_bits_g.prefs.with(|p| p.network_in_bits),
                            move |v| c_bits_s.prefs.update(|p| p.network_in_bits = v),
                        ),
                    )
                    .into_element(),
                ],
            ))
    }

    fn prefs_processes_body(controller: AppController) -> impl IntoElement {
        let c_int_g = controller.clone();
        let c_int_s = controller.clone();
        let c_sm_g = controller.clone();
        let c_sm_s = controller.clone();
        let c_warn_g = controller.clone();
        let c_warn_s = controller.clone();
        let c_div_g = controller.clone();
        let c_div_s = controller.clone();
        let c_iec_g = controller.clone();
        let c_iec_s = controller.clone();

        macro_rules! col_toggle {
            ($label:literal, $field:ident) => {{
                let cg = controller.clone();
                let cs = controller.clone();
                Controls::preference_row(
                    $label,
                    None,
                    Controls::toggle_switch(
                        $label,
                        move || cg.prefs.with(|p| p.process_columns.$field),
                        move |v| cs.prefs.update(|p| p.process_columns.$field = v),
                    ),
                )
                .into_element()
            }};
        }

        view()
            .w_full()
            .flex_col()
            .gap_3p5()
            .child(Self::prefs_group(
                "行为",
                vec![
                    Controls::preference_row(
                        "更新间隔秒数(U)",
                        None,
                        Controls::step_number_input(
                            "进程更新间隔秒数",
                            0.5,
                            30.0,
                            0.5,
                            move || Some(c_int_g.prefs.with(|p| p.processes_interval_secs)),
                            move |v| c_int_s.prefs.update(|p| p.processes_interval_secs = v),
                        ),
                    )
                    .into_element(),
                    Controls::preference_row(
                        "启用平滑刷新(S)",
                        None,
                        Controls::toggle_switch(
                            "启用平滑刷新",
                            move || c_sm_g.prefs.with(|p| p.smooth_refresh),
                            move |v| c_sm_s.prefs.update(|p| p.smooth_refresh = v),
                        ),
                    )
                    .into_element(),
                    Controls::preference_row(
                        "结束或强制停止进程前警告(F)",
                        None,
                        Controls::toggle_switch(
                            "操作前警告",
                            move || c_warn_g.prefs.with(|p| p.warn_before_kill),
                            move |v| c_warn_s.prefs.update(|p| p.warn_before_kill = v),
                        ),
                    )
                    .into_element(),
                    Controls::preference_row(
                        "总 CPU 使用率除以 CPU 数(D)",
                        None,
                        Controls::toggle_switch(
                            "CPU 除以核心数",
                            move || c_div_g.prefs.with(|p| p.divide_cpu_by_cores),
                            move |v| {
                                c_div_s.prefs.update(|p| p.divide_cpu_by_cores = v);
                                c_div_s.sample_processes_now();
                            },
                        ),
                    )
                    .into_element(),
                    Controls::preference_row(
                        "以 IEC 标准显示内存",
                        None,
                        Controls::toggle_switch(
                            "进程 IEC 内存单位",
                            move || c_iec_g.prefs.with(|p| p.processes_iec),
                            move |v| c_iec_s.prefs.update(|p| p.processes_iec = v),
                        ),
                    )
                    .into_element(),
                ],
            ))
            .child(Self::prefs_group(
                "信息字段（列表中显示的进程信息）",
                vec![
                    col_toggle!("名称", name),
                    col_toggle!("ID", pid),
                    col_toggle!("用户", user),
                    col_toggle!("状态", state),
                    col_toggle!("虚拟内存", virtual_mem),
                    col_toggle!("常驻内存", resident_mem),
                    col_toggle!("共享内存", shared_mem),
                    col_toggle!("CPU", cpu),
                    col_toggle!("内存", memory),
                    col_toggle!("磁盘读取总计", disk_read_total),
                    col_toggle!("磁盘写入总计", disk_write_total),
                    col_toggle!("磁盘读取", disk_read_rate),
                    col_toggle!("磁盘写入", disk_write_rate),
                    col_toggle!("优先级", priority),
                ],
            ))
    }

    fn prefs_filesystems_body(controller: AppController) -> impl IntoElement {
        let c_int_g = controller.clone();
        let c_int_s = controller.clone();
        let c_all_g = controller.clone();
        let c_all_s = controller.clone();

        macro_rules! fs_toggle {
            ($label:literal, $field:ident) => {{
                let cg = controller.clone();
                let cs = controller.clone();
                Controls::preference_row(
                    $label,
                    None,
                    Controls::toggle_switch(
                        $label,
                        move || cg.prefs.with(|p| p.fs_columns.$field),
                        move |v| cs.prefs.update(|p| p.fs_columns.$field = v),
                    ),
                )
                .into_element()
            }};
        }

        view()
            .w_full()
            .flex_col()
            .gap_3p5()
            .child(Self::prefs_group(
                "行为",
                vec![
                    Controls::preference_row(
                        "更新间隔秒数(U)",
                        None,
                        Controls::step_number_input(
                            "文件系统更新间隔秒数",
                            1.0,
                            60.0,
                            1.0,
                            move || Some(c_int_g.prefs.with(|p| p.fs_interval_secs)),
                            move |v| c_int_s.prefs.update(|p| p.fs_interval_secs = v),
                        ),
                    )
                    .into_element(),
                    Controls::preference_row(
                        "显示所有文件系统(A)",
                        Some("包括 proc、sysfs、tmpfs 等伪文件系统"),
                        Controls::toggle_switch(
                            "显示所有文件系统",
                            move || c_all_g.prefs.with(|p| p.show_all_filesystems),
                            move |v| {
                                c_all_s.prefs.update(|p| p.show_all_filesystems = v);
                                c_all_s.sample_filesystems_now();
                            },
                        ),
                    )
                    .into_element(),
                ],
            ))
            .child(Self::prefs_group(
                "信息字段（列表中显示的文件系统信息）",
                vec![
                    fs_toggle!("设备", device),
                    fs_toggle!("目录", directory),
                    fs_toggle!("类型", fs_type),
                    fs_toggle!("总计", total),
                    fs_toggle!("空闲", free),
                    fs_toggle!("可用", available),
                    fs_toggle!("已用", used),
                ],
            ))
    }

    fn confirm_signal_dialog(
        controller: AppController,
        identity: ProcessIdentity,
        name: String,
        signal: ProcessSignal,
    ) -> impl IntoElement {
        let c_cancel = controller.clone();
        let c_confirm = controller.clone();

        let desc = match signal {
            ProcessSignal::Kill => "强制杀死进程会立即销毁它，未保存的数据将丢失。",

            ProcessSignal::Stop => "停止进程会暂停其调度执行，可通过「继续进程」恢复。",

            _ => "结束进程将向其发送终止信号，可能会导致未保存的工作丢失。",
        };

        view()
            .w_full()
            .flex_col()
            .child(Self::dialog_header(controller, signal.label(), None))
            .child(
                view()
                    .w_full()
                    .p_4()
                    .flex_col()
                    .gap_3()
                    .child(
                        text(format!(
                            "确定要对「{name}」(PID {}) 执行{}吗？",
                            identity.pid,
                            signal.label()
                        ))
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(Palette::ink),
                    )
                    .child(
                        text(desc)
                            .text_size(px(12.5))
                            .text_color(Palette::ink_muted),
                    )
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .justify_end()
                            .gap_2p5()
                            .pt_2()
                            .child(Controls::action_button(
                                "取消",
                                ButtonVariant::Secondary,
                                ButtonSize::Sm,
                                px(13.0),
                                move || c_cancel.active_dialog.set(None),
                            ))
                            .child(Controls::action_button(
                                signal.label(),
                                ButtonVariant::Danger,
                                ButtonSize::Sm,
                                px(13.0),
                                move || {
                                    c_confirm.active_dialog.set(None);
                                    c_confirm.execute_process_signal(identity, signal);
                                },
                            )),
                    ),
            )
    }

    fn properties_dialog(controller: AppController, identity: ProcessIdentity) -> impl IntoElement {
        let entry = computed({
            let controller = controller.clone();
            move || {
                controller.processes.with(|list| {
                    list.iter()
                        .find(|p| {
                            p.pid == identity.pid && p.starttime_ticks == identity.starttime_ticks
                        })
                        .cloned()
                })
            }
        });
        let c_close = controller.clone();
        let c_iec = controller.clone();

        let field = move |extract: fn(&ProcessEntry, bool) -> String| {
            let c_iec = c_iec.clone();
            move || {
                let iec = c_iec.prefs.with(|p| p.processes_iec);
                entry.with(|opt| {
                    opt.as_ref()
                        .map(|p| extract(p, iec))
                        .unwrap_or_else(|| "已退出".to_owned())
                })
            }
        };

        view()
            .w_full()
            .flex_col()
            .child(Self::dialog_header(controller, "进程属性", None))
            .child(
                view()
                    .w_full()
                    .p_4()
                    .flex_col()
                    .gap_2()
                    .child(
                        when(
                            move || entry.with(Option::is_some),
                            move || {
                                view()
                                    .w_full()
                                    .flex_col()
                                    .gap_1()
                                    .child(Controls::kv_row(
                                        "进程名称",
                                        field(|p, _| p.name.clone()),
                                        KvValueStyle::Plain,
                                    ))
                                    .child(Controls::kv_row(
                                        "PID",
                                        field(|p, _| p.pid.to_string()),
                                        KvValueStyle::Tabular,
                                    ))
                                    .child(Controls::kv_row(
                                        "父进程 PPID",
                                        field(|p, _| p.ppid.to_string()),
                                        KvValueStyle::Tabular,
                                    ))
                                    .child(Controls::kv_row(
                                        "用户",
                                        field(|p, _| p.user.clone()),
                                        KvValueStyle::Plain,
                                    ))
                                    .child(Controls::kv_row(
                                        "状态",
                                        field(|p, _| p.state.label().to_owned()),
                                        KvValueStyle::Plain,
                                    ))
                                    .child(Controls::kv_row(
                                        "线程数",
                                        field(|p, _| p.threads.to_string()),
                                        KvValueStyle::Tabular,
                                    ))
                                    .child(Controls::kv_row(
                                        "CPU 占用",
                                        field(|p, _| format!("{:.1}%", p.cpu_percent)),
                                        KvValueStyle::Tabular,
                                    ))
                                    .child(Controls::kv_row(
                                        "内存",
                                        field(|p, iec| TelemetryFormat::bytes(p.memory_bytes, iec)),
                                        KvValueStyle::Tabular,
                                    ))
                                    .child(Controls::kv_row(
                                        "常驻内存",
                                        field(|p, iec| {
                                            TelemetryFormat::bytes(p.resident_bytes, iec)
                                        }),
                                        KvValueStyle::Tabular,
                                    ))
                                    .child(Controls::kv_row(
                                        "虚拟内存",
                                        field(|p, iec| {
                                            TelemetryFormat::bytes(p.virtual_bytes, iec)
                                        }),
                                        KvValueStyle::Tabular,
                                    ))
                                    .child(Controls::kv_row(
                                        "命令行",
                                        field(|p, _| {
                                            if p.cmdline.is_empty() {
                                                p.name.clone()
                                            } else {
                                                p.cmdline.clone()
                                            }
                                        }),
                                        KvValueStyle::Mono,
                                    ))
                            },
                        )
                        .otherwise(|| {
                            text("该进程已退出。")
                                .text_size(px(13.0))
                                .text_color(Palette::ink_muted)
                        }),
                    )
                    .child(view().w_full().flex_row().justify_end().pt_2().child(
                        Controls::action_button(
                            "关闭",
                            ButtonVariant::Primary,
                            ButtonSize::Sm,
                            px(13.0),
                            move || c_close.active_dialog.set(None),
                        ),
                    )),
            )
    }

    fn search_open_files_dialog(controller: AppController) -> impl IntoElement {
        let c_get = controller.clone();
        let c_set = controller.clone();
        let c_run = controller.clone();
        let c_res = controller.clone();

        view()
            .w_full()
            .flex_col()
            .child(Self::dialog_header(controller, "搜索打开的文件", None))
            .child(
                view()
                    .w_full()
                    .p_4()
                    .flex_col()
                    .gap_3()
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                Controls::text_field(
                                    "输入文件名或路径关键字…",
                                    px(13.0),
                                    move || c_get.open_files_query.get(),
                                    move |v| c_set.open_files_query.set(v),
                                )
                                .flex_1(),
                            )
                            .child(Controls::action_button(
                                "查找",
                                ButtonVariant::Primary,
                                ButtonSize::Sm,
                                px(13.0),
                                move || c_run.run_open_files_search(),
                            )),
                    )
                    .child(
                        scroll()
                            .w_full()
                            .h(px(300.0))
                            .rounded(Palette::radius)
                            .border_1()
                            .border_color(Palette::border)
                            .bg(Palette::surface)
                            .p_2()
                            .child(when(
                                {
                                    let c = c_res.clone();
                                    move || c.open_files_results.with(|r| r.is_empty())
                                },
                                move || {
                                    view()
                                        .w_full()
                                        .py_8()
                                        .items_center()
                                        .child(
                                            text("输入关键字并点击查找（仅扫描当前有读取权限的进程句柄）")
                                                .text_size(px(12.5))
                                                .text_color(Palette::ink_muted),
                                        )
                                },
                            ))
                            .child(
                                view().w_full().flex_col().gap_1().child(each(
                                    move || c_res.open_files_results.get(),
                                    |item| format!("{}:{}:{}", item.pid, item.fd, item.target),
                                    |item, _| {
                                        let row = item.get_untracked();
                                        view()
                                            .w_full()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(Palette::card)
                                            .child(
                                                Controls::numeric_text(
                                                    format!("{} ({})", row.process_name, row.pid),
                                                    px(12.0),
                                                )
                                                .w(px(160.0))
                                                .truncate(),
                                            )
                                            .child(
                                                Controls::mono_text(row.target, px(11.5))
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .text_color(Palette::ink_muted)
                                                    .truncate(),
                                            )
                                    },
                                )),
                            ),
                    ),
            )
    }

    fn shortcuts_dialog(controller: AppController) -> impl IntoElement {
        let items = [
            ("立即刷新", "Ctrl+R"),
            ("切换进程搜索栏", "Ctrl+F"),
            ("切换显示依赖关系", "Ctrl+D"),
            ("结束选中进程", "Del"),
            ("查看选中进程属性", "Alt+Enter"),
            ("打开首选项", "Ctrl+,"),
            ("显示键盘快捷键", "Ctrl+?"),
            ("关闭当前弹窗或搜索栏", "Esc"),
        ];

        view()
            .w_full()
            .flex_col()
            .child(Self::dialog_header(controller, "键盘快捷键", None))
            .child(
                view()
                    .w_full()
                    .p_4()
                    .flex_col()
                    .gap_2()
                    .children(items.into_iter().map(|(label, key)| {
                        Controls::kv_row(label, move || key.to_owned(), KvValueStyle::Mono)
                    })),
            )
    }

    fn about_dialog(controller: AppController) -> impl IntoElement {
        view()
            .w_full()
            .flex_col()
            .child(Self::dialog_header(controller, "关于系统监视器", None))
            .child(
                view()
                    .w_full()
                    .p_5()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .child(
                        view()
                            .size(px(52.0))
                            .rounded_xl()
                            .bg(move || Palette::primary().opacity(0.14))
                            .items_center()
                            .justify_center()
                            .child(IconKind::Activity.render(px(28.0), Palette::primary)),
                    )
                    .child(
                        text("系统监视器")
                            .text_size(px(16.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(Palette::ink),
                    )
                    .child(
                        text("查看当前进程并监视系统状态")
                            .text_size(px(13.0))
                            .text_color(Palette::ink_muted),
                    )
                    .child(
                        Controls::numeric_text("v0.1.0 · NSH + nsh-gpui", px(12.0))
                            .text_color(Palette::ink_muted),
                    ),
            )
    }
}
