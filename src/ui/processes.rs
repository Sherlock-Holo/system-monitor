//! 进程管理视图（对齐最新 GNOME System Monitor 风格）：
//! - 可收展搜索条
//! - 虚拟化 `DataTable`（支持排序、列宽拖拽、依赖关系树状缩进展开、右键信号菜单）
//! - 底部「结束进程」与「属性」操作栏

use nsh_base::{
    DataTable, DataTableAlign, DataTableApi, DataTableCell, DataTableColumn, DataTableContextMenu,
    DataTableRows, DataTableSelection, DataTableTarget, MenuElement,
};
use nsh_core::prelude::*;

use super::controls::{BadgeTone, ButtonSize, ButtonVariant, Controls};
use super::icons::IconKind;
use super::motion::MotionTokens;
use super::palette::Palette;
use crate::state::AppController;
use crate::sys::{
    PriorityLevel, ProcessColumnsConfig, ProcessRowItem, ProcessSignal, ProcessSortKey,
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

        view()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex_col()
            .p_3()
            .gap_2p5()
            .child(Self::search_strip(controller.clone()))
            .child(Self::process_table(controller.clone(), rows_data))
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
    ) -> impl IntoElement {
        let ctrl_cols = controller.clone();
        let ctrl_table = controller.clone();
        let ctrl_sort = controller.clone();
        let ctrl_select = controller.clone();
        let ctrl_double = controller.clone();
        let ctrl_render = controller.clone();
        let ctrl_menu = controller.clone();
        let ctrl_sel_prop = controller.clone();
        let ctrl_anchor = controller.clone();
        let ctrl_wrap = controller;

        // 右键菜单的锚点容器：`DataTable` 占满它；零尺寸锚点放在指针换算出的局部位置。
        let container_ref = element_ref();

        let columns = computed(move || {
            ctrl_cols
                .prefs
                .with(|p| Self::build_columns(&p.process_columns))
        });

        let table_rows = computed(move || {
            let iec = ctrl_table.prefs.with(|p| p.processes_iec);

            rows_data.with(|list| Self::build_table_rows(list, iec))
        });

        let selection_prop = computed(move || {
            let target = ctrl_sel_prop.selected_process.get()?;

            let row_idx = rows_data
                .with(|list| list.iter().position(|item| item.entry.identity() == target))?;

            let mut sel = DataTableSelection::default();
            sel.row = Some(row_idx as u32);

            Some(sel)
        });

        let table = Controls::sortable_data_table("进程列表", columns, ctrl_sort.process_sort)
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .data(table_rows)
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
                        // 必须追踪读取：树上折叠/展开只改 `expanded` 与行集合，名称文本不变，
                        // 于是 `DataTable` 的 `row_hash` 不变、不会重发该单元格，箭头就会停在旧状态。
                        // 只有订阅 `rows_data` 本单元格才会在树结构变化时重绘（真实缺陷，非 0.9 独有）。
                        let item = rows_data.with(|list| list.get(row_idx).cloned());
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
                        // 同 Name 列：状态文本可能不变而所属行改变，需追踪读取以跟随树结构。
                        let state = rows_data.with(|list| list.get(row_idx).map(|i| i.entry.state));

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
                    ctrl_double.open_process_properties(id);
                }
            })
            .on_context_menu(move |ev: &DataTableContextMenu| {
                let Some(row) = ev.row else {
                    return;
                };
                let Some(item) = rows_data.with_untracked(|list| list.get(row as usize).cloned())
                else {
                    return;
                };

                // 右键当下立即锁定不可变 ProcessIdentity，防止刷新重排后误杀其他行进程。
                let id = item.entry.identity();

                ctrl_menu.selected_process.set(Some(id));
                ctrl_menu.process_menu_target.set(Some(id));

                // `DataTable` 自己监听右键（`nsh-core` 规定 context menu 只有一个监听者），
                // 外层 `ContextMenu` 收不到事件；因此把指针位置换成本容器的局部坐标，
                // 由容器内的零尺寸锚点定位，菜单仍是应用自绘的 `Controls::point_menu`。
                let container = container_ref;
                let at = ctrl_menu.process_menu_at;
                let open = ctrl_menu.process_menu_open;
                let (x, y) = (ev.x, ev.y);

                spawn(async move {
                    let Some(measured) = container.measure().await else {
                        return;
                    };

                    at.set(Point {
                        x: x - measured.page.x,
                        y: y - measured.page.y,
                    });
                    open.set(true);
                });
            });

        // 右键菜单的锚点：零尺寸绝对定位视图，位置由 `onContextMenu` 换算出的局部坐标决定。
        let anchor = view()
            .absolute()
            .left(move || px(ctrl_anchor.process_menu_at.get().x.0))
            .top(move || px(ctrl_anchor.process_menu_at.get().y.0))
            .size_0();

        let table_handle = component_ref::<DataTable>();

        view()
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .element_ref(&container_ref)
            .child(table.component_ref(&table_handle))
            .child(Self::process_menu(ctrl_wrap, anchor, table_handle))
    }

    /// 进程行的右键菜单（应用自绘 `Menu`，与工具栏菜单同一套 token 与动效）。
    ///
    /// `DataTable` 自己监听右键（`nsh-core` 规定 context menu 只有一个监听者），
    /// 外层 `ContextMenu` 收不到事件；菜单内容在打开时才生成，目标取自右键当下
    /// 锁定的 `process_menu_target`。
    fn process_menu(
        controller: AppController,
        anchor: impl IntoElement,
        table: ComponentRef<DataTable>,
    ) -> MenuElement {
        let c_prop = controller.clone();
        let c_maps = controller.clone();
        let c_files = controller.clone();
        let c_priority = controller.clone();
        let c_affinity = controller.clone();
        let c_stop = controller.clone();
        let c_cont = controller.clone();
        let c_term = controller.clone();
        let c_kill = controller.clone();
        let c_close = controller.clone();
        let c_target = controller.clone();

        let mut menu = Controls::point_menu(
            anchor,
            {
                let c = controller.clone();
                move || c.process_menu_open.get()
            },
            move |open| {
                c_close.process_menu_open.set(open);

                if !open {
                    // 只回收「菜单目标态」：右键行的高亮与被操作对象。
                    // `selected_process` 是选择态，属于用户的操作对象，不能因浮层关闭而抹掉。
                    c_close.process_menu_target.set(None);

                    if let Some(api) = table.api::<DataTableApi>() {
                        api.clear_menu_target();
                    }
                }
            },
        )
        .child(Controls::menu_item(
            Some(IconKind::Info),
            "属性",
            Some("Alt+Enter"),
            false,
            move || {
                if let Some(id) = c_target.process_menu_target.get_untracked() {
                    c_prop.open_process_properties(id);
                }
            },
        ))
        .child(Controls::menu_separator())
        .child(Controls::menu_item(
            Some(IconKind::MemoryStick),
            "内存映射",
            Some("Ctrl+M"),
            false,
            move || {
                if let Some(id) = c_target.process_menu_target.get_untracked() {
                    c_maps.open_memory_maps(id);
                }
            },
        ))
        .child(Controls::menu_item(
            Some(IconKind::FileSearch),
            "打开的文件",
            Some("Ctrl+O"),
            false,
            move || {
                if let Some(id) = c_target.process_menu_target.get_untracked() {
                    c_files.open_process_files(id);
                }
            },
        ))
        .child(Controls::menu_separator());

        let mut priority = Controls::submenu_item(IconKind::ArrowUp, "改变优先级");

        for level in PriorityLevel::ALL {
            let c_pick = c_priority.clone();

            priority = priority.child(Controls::menu_radio_item(
                level.label(),
                {
                    let c = c_priority.clone();

                    move || {
                        c.process_menu_target.get().is_some_and(|id| {
                            c.processes
                                .with(|list| {
                                    list.iter()
                                        .find(|p| p.identity() == id)
                                        .map(|p| PriorityLevel::from_nice(p.nice) == level)
                                })
                                .unwrap_or(false)
                        })
                    }
                },
                move || {
                    if let Some(id) = c_pick.process_menu_target.get_untracked() {
                        c_pick.set_process_priority(id, level);
                    }
                },
            ));
        }

        let c_custom = c_priority;

        priority = priority
            .child(Controls::menu_separator())
            .child(Controls::menu_item(
                None,
                "自定义…",
                None,
                false,
                move || {
                    if let Some(id) = c_custom.process_menu_target.get_untracked() {
                        c_custom.open_set_priority(id);
                    }
                },
            ));

        menu = menu
            .child(priority)
            .child(Controls::menu_item(
                Some(IconKind::SlidersHorizontal),
                "设置亲和性…",
                None,
                false,
                move || {
                    if let Some(id) = c_affinity.process_menu_target.get_untracked() {
                        c_affinity.open_set_affinity(id);
                    }
                },
            ))
            .child(Controls::menu_separator())
            .child(Controls::menu_item(
                Some(IconKind::Pause),
                "暂停",
                None,
                false,
                move || {
                    if let Some(id) = c_stop.process_menu_target.get_untracked() {
                        c_stop.request_process_signal(id, ProcessSignal::Stop);
                    }
                },
            ))
            .child(Controls::menu_item(
                Some(IconKind::Play),
                "恢复",
                None,
                false,
                move || {
                    if let Some(id) = c_cont.process_menu_target.get_untracked() {
                        c_cont.request_process_signal(id, ProcessSignal::Cont);
                    }
                },
            ))
            .child(Controls::menu_separator())
            .child(Controls::menu_item(
                Some(IconKind::OctagonX),
                "结束进程…",
                Some("Del"),
                true,
                move || {
                    if let Some(id) = c_term.process_menu_target.get_untracked() {
                        c_term.request_process_signal(id, ProcessSignal::Term);
                    }
                },
            ))
            .child(Controls::menu_item(
                Some(IconKind::AlertCircle),
                "强制停止…",
                Some("Ctrl+K"),
                true,
                move || {
                    if let Some(id) = c_kill.process_menu_target.get_untracked() {
                        c_kill.request_process_signal(id, ProcessSignal::Kill);
                    }
                },
            ));

        menu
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
                            c_prop.open_process_properties(id);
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
        c.sortable = false;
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
