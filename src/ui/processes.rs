//! 进程管理视图（对齐最新 GNOME System Monitor 风格）：
//! - 可收展搜索条
//! - 虚拟化 `DataTable`（支持排序、列宽拖拽、依赖关系树状缩进展开、右键信号菜单）
//! - 底部「结束进程」与「属性」操作栏

use nsh_base::{
    ContextMenuEvents, DataTableAlign, DataTableCell, DataTableColumn, DataTableContextMenu,
    DataTableRows, DataTableSelection, DataTableSort, DataTableSortDirection, DataTableTarget,
};
use nsh_core::prelude::*;

use super::controls::{BadgeTone, ButtonSize, ButtonVariant, Controls};
use super::icons::IconKind;
use super::motion::MotionTokens;
use super::palette::Palette;
use crate::state::{ActiveDialog, AppController, SortSpec};
use crate::sys::{
    ProcessColumnsConfig, ProcessIdentity, ProcessRowItem, ProcessSignal, ProcessSortKey,
    ProcessState, TelemetryFormat,
};

/// 进程管理主视图。
pub struct ProcessesView;

impl ProcessesView {
    pub fn render(controller: AppController) -> impl IntoElement {
        let rows_data = computed({
            let controller = controller.clone();

            move || controller.visible_process_rows()
        });

        let context_target = signal(None::<ProcessIdentity>);

        view()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex_col()
            .p_3()
            .gap_2p5()
            .child(Self::search_strip(controller.clone()))
            .child(Self::process_table(
                controller.clone(),
                rows_data,
                context_target,
            ))
            .child(Self::bottom_bar(controller, rows_data))
    }

    fn search_strip(controller: AppController) -> impl IntoElement {
        when(
            {
                let controller = controller.clone();

                move || controller.process_search_open.get()
            },
            move || {
                let reveal = MotionTokens::entering(MotionTokens::DISTANCE_XS);
                let c_get = controller.clone();
                let c_set = controller.clone();
                let c_clear = controller.clone();

                view().bind_motion(&reveal).w_full().items_center().child(
                    view()
                        .w(px(360.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_2p5()
                        .py_1()
                        .rounded(Palette::radius)
                        .bg(Palette::card)
                        .border_1()
                        .border_color(Palette::border_strong)
                        .child(IconKind::Search.render(px(14.5), Palette::ink_muted))
                        .child(
                            Controls::text_field(
                                "按进程名、PID、用户或命令行搜索…",
                                px(13.0),
                                move || c_get.process_search_query.get(),
                                move |val| c_set.process_search_query.set(val),
                            )
                            .flex_1()
                            .border_none()
                            .bg(AdaptiveColor::TRANSPARENT)
                            .px_1()
                            .py_0p5(),
                        )
                        .child(when(
                            move || !c_clear.process_search_query.get().is_empty(),
                            move || {
                                Controls::icon_button(
                                    IconKind::Close,
                                    "清空搜索",
                                    "清空搜索",
                                    px(13.0),
                                    px(24.0),
                                    ButtonVariant::Ghost,
                                    move || controller.process_search_query.set(String::new()),
                                )
                            },
                        )),
                )
            },
        )
    }

    fn process_table(
        controller: AppController,
        rows_data: Memo<Vec<ProcessRowItem>>,
        context_target: Signal<Option<ProcessIdentity>>,
    ) -> impl IntoElement {
        let ctrl_cols = controller.clone();
        let ctrl_table = controller.clone();
        let ctrl_sort = controller.clone();
        let ctrl_select = controller.clone();
        let ctrl_double = controller.clone();
        let ctrl_render = controller.clone();
        let ctrl_menu = controller.clone();
        let ctrl_sel_prop = controller.clone();

        let columns = computed(move || {
            ctrl_cols
                .prefs
                .with(|p| Self::build_columns(&p.process_columns))
        });

        let table_rows = computed(move || {
            let iec = ctrl_table.prefs.with(|p| p.processes_iec);

            rows_data.with(|list| Self::build_table_rows(list, iec))
        });

        let sort_prop = computed(move || {
            ctrl_sort.process_sort.get().map(|s| {
                let mut sort = DataTableSort::default();
                sort.key = SharedString::from(s.key.as_key());
                sort.direction = if s.ascending {
                    DataTableSortDirection::Ascending
                } else {
                    DataTableSortDirection::Descending
                };

                sort
            })
        });

        let selection_prop = computed(move || {
            let target = ctrl_sel_prop.selected_process.get()?;

            let row_idx = rows_data
                .with(|list| list.iter().position(|item| item.entry.identity() == target))?;

            let mut sel = DataTableSelection::default();
            sel.row = Some(row_idx as u32);

            Some(sel)
        });

        let table = Controls::styled_data_table("进程列表")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .columns(columns)
            .data(table_rows)
            .sort(sort_prop)
            .selection(selection_prop)
            .empty(
                view()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(IconKind::Activity.render(px(28.0), Palette::ink_subtle))
                    .child(
                        text("没有匹配的进程")
                            .text_size(px(13.5))
                            .text_color(Palette::ink_muted),
                    ),
            )
            .render_cell(move |cell: &DataTableCell| {
                let row_idx = cell.row as usize;

                match ProcessSortKey::from_key(cell.key.as_ref()) {
                    Some(ProcessSortKey::Name) => {
                        let item = rows_data.with_untracked(|list| list.get(row_idx).cloned());
                        let ctrl_toggle = ctrl_render.clone();

                        if let Some(item) = item {
                            let indent = px((item.depth.min(8) as f32) * 16.0);
                            let pid = item.entry.pid;

                            return view()
                                .w_full()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .pl(indent)
                                .child(if item.has_children {
                                    Controls::tree_toggle_button(item.expanded, move || {
                                        ctrl_toggle.toggle_process_tree_expand(pid);
                                    })
                                    .into_element()
                                } else {
                                    view().w(px(6.0)).into_element()
                                })
                                .child(
                                    text(item.entry.name)
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(Palette::ink)
                                        .truncate(),
                                )
                                .into_element();
                        }

                        text(cell.text.clone())
                            .text_size(px(12.0))
                            .text_color(Palette::ink_body)
                            .truncate()
                            .into_element()
                    }

                    Some(ProcessSortKey::User | ProcessSortKey::Priority) => {
                        text(cell.text.clone())
                            .text_size(px(12.0))
                            .text_color(Palette::ink_body)
                            .truncate()
                            .into_element()
                    }

                    Some(ProcessSortKey::State) => {
                        let state = rows_data
                            .with_untracked(|list| list.get(row_idx).map(|i| i.entry.state));

                        let tone = match state {
                            Some(ProcessState::Running) => BadgeTone::Success,

                            Some(ProcessState::Stopped | ProcessState::Zombie) => BadgeTone::Danger,

                            Some(ProcessState::DiskSleep) => BadgeTone::Warning,

                            _ => BadgeTone::Neutral,
                        };

                        Controls::badge(cell.text.clone(), move || tone, px(11.0)).into_element()
                    }

                    _ => Controls::numeric_text(cell.text.clone(), px(12.0))
                        .text_color(Palette::ink_body)
                        .truncate()
                        .into_element(),
                }
            })
            .on_selection_change(move |sel: &Option<DataTableSelection>| {
                context_target.set(None);

                let picked = sel
                    .and_then(|s| s.row)
                    .and_then(|idx| {
                        rows_data.with_untracked(|list| list.get(idx as usize).cloned())
                    })
                    .map(|item| item.entry.identity());

                ctrl_select.selected_process.set(picked);
            })
            .on_double_press(move |target: &DataTableTarget| {
                if let Some(row) = target.row
                    && let Some(item) =
                        rows_data.with_untracked(|list| list.get(row as usize).cloned())
                {
                    let id = item.entry.identity();

                    ctrl_double.selected_process.set(Some(id));
                    ctrl_double
                        .active_dialog
                        .set(Some(ActiveDialog::ProcessProperties(id)));
                }
            })
            .on_sort_change(move |next: &Option<DataTableSort>| {
                let mapped = next.as_ref().and_then(|s| {
                    ProcessSortKey::from_key(s.key.as_ref()).map(|key| SortSpec {
                        key,
                        ascending: s.direction == DataTableSortDirection::Ascending,
                    })
                });

                controller.process_sort.set(mapped);
            })
            .on_context_menu(move |ev: &DataTableContextMenu| {
                if let Some(row) = ev.row
                    && let Some(item) =
                        rows_data.with_untracked(|list| list.get(row as usize).cloned())
                {
                    // 右键当下立即锁定不可变 ProcessIdentity，防止刷新重排后误杀其他行进程。
                    let id = item.entry.identity();

                    context_target.set(Some(id));
                    ctrl_menu.selected_process.set(Some(id));
                } else {
                    context_target.set(None);
                }
            });

        let target_identity = move || {
            context_target
                .get()
                .or_else(|| ctrl_menu.selected_process.get())
        };

        let c_stop = ctrl_menu.clone();
        let c_cont = ctrl_menu.clone();
        let c_term = ctrl_menu.clone();
        let c_kill = ctrl_menu.clone();
        let c_prop = ctrl_menu;

        Controls::context_menu(table)
            .on_open_change(move |ev: &ContextMenuEvents| {
                if let ContextMenuEvents::OpenChange(false, _) = ev {
                    context_target.set(None);
                }
            })
            .child(Controls::menu_item(
                Some(IconKind::Pause),
                "停止进程",
                None,
                false,
                move || {
                    if let Some(id) = target_identity() {
                        c_stop.request_process_signal(id, ProcessSignal::Stop);
                    }
                },
            ))
            .child(Controls::menu_item(
                Some(IconKind::Play),
                "继续进程",
                None,
                false,
                move || {
                    if let Some(id) = target_identity() {
                        c_cont.request_process_signal(id, ProcessSignal::Cont);
                    }
                },
            ))
            .child(Controls::menu_separator())
            .child(Controls::menu_item(
                Some(IconKind::OctagonX),
                "结束进程",
                Some("Del"),
                true,
                move || {
                    if let Some(id) = target_identity() {
                        c_term.request_process_signal(id, ProcessSignal::Term);
                    }
                },
            ))
            .child(Controls::menu_item(
                Some(IconKind::AlertCircle),
                "强制杀死",
                None,
                true,
                move || {
                    if let Some(id) = target_identity() {
                        c_kill.request_process_signal(id, ProcessSignal::Kill);
                    }
                },
            ))
            .child(Controls::menu_separator())
            .child(Controls::menu_item(
                Some(IconKind::Info),
                "属性",
                Some("Alt+Enter"),
                false,
                move || {
                    if let Some(id) = target_identity() {
                        c_prop
                            .active_dialog
                            .set(Some(ActiveDialog::ProcessProperties(id)));
                    }
                },
            ))
    }

    fn bottom_bar(
        controller: AppController,
        rows_data: Memo<Vec<ProcessRowItem>>,
    ) -> impl IntoElement {
        let c_end = controller.clone();
        let c_end_dis = controller.clone();
        let c_prop = controller.clone();
        let c_prop_dis = controller.clone();
        let c_count = controller.clone();

        view()
            .w_full()
            .flex_row()
            .items_center()
            .justify_between()
            .pt_1()
            .child(
                Controls::action_button(
                    "结束进程",
                    ButtonVariant::Danger,
                    ButtonSize::Sm,
                    px(13.0),
                    move || {
                        if let Some(id) = c_end.selected_process.get_untracked() {
                            c_end.request_process_signal(id, ProcessSignal::Term);
                        }
                    },
                )
                .disabled(move || c_end_dis.selected_process.get().is_none()),
            )
            .child(
                Controls::numeric_text(
                    move || {
                        let count = rows_data.with(|r| r.len());
                        let filter = c_count.process_filter.get().label();

                        format!("{filter}：{count} 个")
                    },
                    px(12.0),
                )
                .text_color(Palette::ink_muted),
            )
            .child(
                Controls::icon_button(
                    IconKind::Info,
                    "进程属性",
                    "查看选中进程属性",
                    px(15.0),
                    px(32.0),
                    ButtonVariant::Secondary,
                    move || {
                        if let Some(id) = c_prop.selected_process.get_untracked() {
                            c_prop
                                .active_dialog
                                .set(Some(ActiveDialog::ProcessProperties(id)));
                        }
                    },
                )
                .disabled(move || c_prop_dis.selected_process.get().is_none()),
            )
    }

    fn column(
        key: ProcessSortKey,
        title: &str,
        width: f32,
        align: DataTableAlign,
        hidden: bool,
    ) -> DataTableColumn {
        let mut c = DataTableColumn::default();
        c.key = SharedString::from(key.as_key());
        c.title = Some(SharedString::from(title.to_owned()));
        c.width = Some(px(width));
        c.align = align;
        c.sortable = true;
        c.hidden = hidden;

        c
    }

    fn build_columns(cfg: &ProcessColumnsConfig) -> Vec<DataTableColumn> {
        let mut name = Self::column(
            ProcessSortKey::Name,
            "名称",
            220.0,
            DataTableAlign::Start,
            !cfg.name,
        );
        name.grow = Some(1.0);

        vec![
            name,
            Self::column(
                ProcessSortKey::Cpu,
                "% CPU",
                78.0,
                DataTableAlign::End,
                !cfg.cpu,
            ),
            Self::column(
                ProcessSortKey::Pid,
                "ID",
                76.0,
                DataTableAlign::End,
                !cfg.pid,
            ),
            Self::column(
                ProcessSortKey::User,
                "用户",
                96.0,
                DataTableAlign::Start,
                !cfg.user,
            ),
            Self::column(
                ProcessSortKey::State,
                "状态",
                86.0,
                DataTableAlign::Start,
                !cfg.state,
            ),
            Self::column(
                ProcessSortKey::Memory,
                "内存",
                96.0,
                DataTableAlign::End,
                !cfg.memory,
            ),
            Self::column(
                ProcessSortKey::VirtualMemory,
                "虚拟内存",
                96.0,
                DataTableAlign::End,
                !cfg.virtual_mem,
            ),
            Self::column(
                ProcessSortKey::ResidentMemory,
                "常驻内存",
                96.0,
                DataTableAlign::End,
                !cfg.resident_mem,
            ),
            Self::column(
                ProcessSortKey::SharedMemory,
                "共享内存",
                96.0,
                DataTableAlign::End,
                !cfg.shared_mem,
            ),
            Self::column(
                ProcessSortKey::DiskReadTotal,
                "磁盘读取总计",
                106.0,
                DataTableAlign::End,
                !cfg.disk_read_total,
            ),
            Self::column(
                ProcessSortKey::DiskWriteTotal,
                "磁盘写入总计",
                106.0,
                DataTableAlign::End,
                !cfg.disk_write_total,
            ),
            Self::column(
                ProcessSortKey::DiskReadRate,
                "磁盘读取",
                96.0,
                DataTableAlign::End,
                !cfg.disk_read_rate,
            ),
            Self::column(
                ProcessSortKey::DiskWriteRate,
                "磁盘写入",
                96.0,
                DataTableAlign::End,
                !cfg.disk_write_rate,
            ),
            Self::column(
                ProcessSortKey::Priority,
                "优先级",
                80.0,
                DataTableAlign::Start,
                !cfg.priority,
            ),
        ]
    }

    fn build_table_rows(items: &[ProcessRowItem], iec: bool) -> DataTableRows {
        let len = items.len();
        let names = items.iter().map(|i| i.entry.name.as_str());

        let cpus = items.iter().map(|i| {
            if i.entry.cpu_percent < 0.05 {
                "—".to_owned()
            } else {
                format!("{:.1}%", i.entry.cpu_percent)
            }
        });

        let pids = items.iter().map(|i| i.entry.pid.to_string());
        let users = items.iter().map(|i| i.entry.user.as_str());
        let states = items.iter().map(|i| i.entry.state.label());
        let mems = items
            .iter()
            .map(|i| TelemetryFormat::bytes(i.entry.memory_bytes, iec));
        let vmems = items
            .iter()
            .map(|i| TelemetryFormat::bytes(i.entry.virtual_bytes, iec));
        let rmems = items
            .iter()
            .map(|i| TelemetryFormat::bytes(i.entry.resident_bytes, iec));
        let smems = items
            .iter()
            .map(|i| TelemetryFormat::bytes(i.entry.shared_bytes, iec));

        let rd_totals = items.iter().map(|i| {
            i.entry
                .disk_read_total
                .map(|v| TelemetryFormat::bytes(v, iec))
                .unwrap_or_else(|| "N/A".to_owned())
        });

        let wr_totals = items.iter().map(|i| {
            i.entry
                .disk_write_total
                .map(|v| TelemetryFormat::bytes(v, iec))
                .unwrap_or_else(|| "N/A".to_owned())
        });

        let rd_rates = items.iter().map(|i| {
            i.entry
                .disk_read_rate
                .filter(|&r| r >= 1.0)
                .map(|r| TelemetryFormat::rate(r, iec, false))
                .unwrap_or_else(|| "—".to_owned())
        });

        let wr_rates = items.iter().map(|i| {
            i.entry
                .disk_write_rate
                .filter(|&r| r >= 1.0)
                .map(|r| TelemetryFormat::rate(r, iec, false))
                .unwrap_or_else(|| "—".to_owned())
        });

        let prios = items.iter().map(|i| i.entry.priority_label());

        DataTableRows::new(len)
            .texts(ProcessSortKey::Name.as_key(), names)
            .texts(ProcessSortKey::Cpu.as_key(), cpus)
            .texts(ProcessSortKey::Pid.as_key(), pids)
            .texts(ProcessSortKey::User.as_key(), users)
            .texts(ProcessSortKey::State.as_key(), states)
            .texts(ProcessSortKey::Memory.as_key(), mems)
            .texts(ProcessSortKey::VirtualMemory.as_key(), vmems)
            .texts(ProcessSortKey::ResidentMemory.as_key(), rmems)
            .texts(ProcessSortKey::SharedMemory.as_key(), smems)
            .texts(ProcessSortKey::DiskReadTotal.as_key(), rd_totals)
            .texts(ProcessSortKey::DiskWriteTotal.as_key(), wr_totals)
            .texts(ProcessSortKey::DiskReadRate.as_key(), rd_rates)
            .texts(ProcessSortKey::DiskWriteRate.as_key(), wr_rates)
            .texts(ProcessSortKey::Priority.as_key(), prios)
    }
}
