//! 文件系统挂载点视图（对齐最新 GNOME System Monitor 风格与首选项）。

use nsh_base::{
    DataTableAlign, DataTableCell, DataTableColumn, DataTableRows, DataTableSelection,
    DataTableSort, DataTableSortDirection,
};
use nsh_core::prelude::*;

use super::controls::Controls;
use super::icons::IconKind;
use super::palette::Palette;
use crate::state::{AppController, SortSpec};
use crate::sys::{FilesystemEntry, FsColumnsConfig, FsSortKey, TelemetryFormat};

/// 文件系统主视图。
pub struct FileSystemsView;

impl FileSystemsView {
    pub fn render(controller: AppController) -> impl IntoElement {
        let rows_data = computed({
            let controller = controller.clone();

            move || controller.visible_filesystems()
        });

        let ctrl_cols = controller.clone();
        let ctrl_table = controller.clone();
        let ctrl_sort = controller.clone();
        let ctrl_sel = controller.clone();

        let columns =
            computed(move || ctrl_cols.prefs.with(|p| Self::build_columns(&p.fs_columns)));

        let table_rows = computed(move || {
            let iec = ctrl_table.prefs.with(|p| p.resources_iec);

            rows_data.with(|list| Self::build_rows(list, iec))
        });

        let sort_prop = computed(move || {
            ctrl_sort.fs_sort.get().map(|s| {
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

        view()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex_col()
            .p_3()
            .gap_2()
            .child(
                Controls::styled_data_table("文件系统列表")
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .columns(columns)
                    .data(table_rows)
                    .sort(sort_prop)
                    .empty(
                        view()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .child(IconKind::HardDrive.render(px(28.0), Palette::ink_subtle))
                            .child(
                                text("没有可显示的文件系统")
                                    .text_size(px(13.5))
                                    .text_color(Palette::ink_muted),
                            ),
                    )
                    .render_cell(move |cell: &DataTableCell| {
                        let row_idx = cell.row as usize;

                        match FsSortKey::from_key(cell.key.as_ref()) {
                            Some(FsSortKey::Device) => view()
                                .w_full()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(IconKind::Disc.render(px(14.5), Palette::ink_muted))
                                .child(
                                    text(cell.text.clone())
                                        .text_size(px(12.5))
                                        .text_color(Palette::ink)
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .truncate(),
                                )
                                .into_element(),

                            Some(FsSortKey::Directory) => text(cell.text.clone())
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Palette::ink)
                                .truncate()
                                .into_element(),

                            Some(FsSortKey::Type) => text(cell.text.clone())
                                .text_size(px(12.5))
                                .text_color(Palette::ink_muted)
                                .truncate()
                                .into_element(),

                            Some(FsSortKey::Percent) => {
                                let pct = rows_data
                                    .with_untracked(|list| {
                                        list.get(row_idx).map(|f| f.used_percent())
                                    })
                                    .unwrap_or(0.0);
                                let label = format!("{:.0}%", pct.round());

                                Controls::capacity_bar(pct, label).into_element()
                            }

                            _ => Controls::numeric_text(cell.text.clone(), px(12.5))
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
                            .map(|fs| fs.mount_point.to_string_lossy().into_owned());

                        ctrl_sel.selected_fs_mount.set(picked);
                    })
                    .on_sort_change(move |next: &Option<DataTableSort>| {
                        let mapped = next.as_ref().and_then(|s| {
                            FsSortKey::from_key(s.key.as_ref()).map(|key| SortSpec {
                                key,
                                ascending: s.direction == DataTableSortDirection::Ascending,
                            })
                        });

                        controller.fs_sort.set(mapped);
                    }),
            )
    }

    fn column(
        key: FsSortKey,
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

    fn build_columns(cfg: &FsColumnsConfig) -> Vec<DataTableColumn> {
        let mut usage = Self::column(
            FsSortKey::Percent,
            "使用率",
            220.0,
            DataTableAlign::Start,
            false,
        );
        usage.grow = Some(1.0);

        vec![
            Self::column(
                FsSortKey::Device,
                "设备",
                180.0,
                DataTableAlign::Start,
                !cfg.device,
            ),
            Self::column(
                FsSortKey::Directory,
                "目录",
                170.0,
                DataTableAlign::Start,
                !cfg.directory,
            ),
            Self::column(
                FsSortKey::Type,
                "类型",
                84.0,
                DataTableAlign::Start,
                !cfg.fs_type,
            ),
            Self::column(
                FsSortKey::Total,
                "总计",
                96.0,
                DataTableAlign::End,
                !cfg.total,
            ),
            Self::column(
                FsSortKey::Free,
                "空闲",
                96.0,
                DataTableAlign::End,
                !cfg.free,
            ),
            Self::column(
                FsSortKey::Available,
                "可用",
                96.0,
                DataTableAlign::End,
                !cfg.available,
            ),
            Self::column(
                FsSortKey::Used,
                "已用",
                96.0,
                DataTableAlign::End,
                !cfg.used,
            ),
            usage,
        ]
    }

    fn build_rows(items: &[FilesystemEntry], iec: bool) -> DataTableRows {
        let len = items.len();
        let devices = items.iter().map(|f| f.device.as_str());
        let dirs = items
            .iter()
            .map(|f| f.mount_point.to_string_lossy().into_owned());
        let types = items.iter().map(|f| f.fs_type.as_str());
        let totals = items
            .iter()
            .map(|f| TelemetryFormat::bytes(f.total_bytes, iec));
        let frees = items
            .iter()
            .map(|f| TelemetryFormat::bytes(f.free_bytes, iec));
        let avails = items
            .iter()
            .map(|f| TelemetryFormat::bytes(f.available_bytes, iec));
        let useds = items
            .iter()
            .map(|f| TelemetryFormat::bytes(f.used_bytes, iec));
        let percents = items.iter().map(|f| format!("{:.0}%", f.used_percent()));

        DataTableRows::new(len)
            .texts(FsSortKey::Device.as_key(), devices)
            .texts(FsSortKey::Directory.as_key(), dirs)
            .texts(FsSortKey::Type.as_key(), types)
            .texts(FsSortKey::Total.as_key(), totals)
            .texts(FsSortKey::Free.as_key(), frees)
            .texts(FsSortKey::Available.as_key(), avails)
            .texts(FsSortKey::Used.as_key(), useds)
            .texts(FsSortKey::Percent.as_key(), percents)
    }
}
