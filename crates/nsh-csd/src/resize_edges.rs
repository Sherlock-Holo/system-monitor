//! 客户端装饰的无边框窗口边缘：透明的八向缩放热区。

use nsh_core::desktop::{ResizeEdge, WindowMode};
use nsh_core::element::desktop;
use nsh_core::prelude::*;

/// 一条边的热区厚度。
const EDGE: f32 = 4.0;

/// 一个角的热区边长。
const CORNER: f32 = 10.0;

/// 窗口外框的缩放热区，覆盖四边与四角。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResizeEdges;

impl ResizeEdges {
    /// 八条热区，按「上、下、左、右、左上、右上、左下、右下」排列，挂在根视图的最后。
    pub fn all() -> Vec<AnyElement> {
        let window = desktop::current_window();

        // 最大化或全屏时窗口由窗口管理器决定尺寸，热区不起作用。
        let active = computed(move || {
            window
                .state()
                .is_none_or(|state| state.mode == WindowMode::Normal)
        });

        Resize::EDGES
            .into_iter()
            .map(|handle| handle.render(active))
            .collect()
    }
}

/// 一条热区：它在窗口边缘的位置、光标，以及它缩放的方向。
#[derive(Debug, Clone, Copy)]
struct Resize {
    edge: ResizeEdge,
    placement: Placement,
    cursor: Cursor,
}

/// 热区在窗口边缘的摆位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placement {
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Resize {
    const EDGES: [Self; 8] = [
        Self {
            edge: ResizeEdge::Top,
            placement: Placement::Top,
            cursor: Cursor::RowResize,
        },
        Self {
            edge: ResizeEdge::Bottom,
            placement: Placement::Bottom,
            cursor: Cursor::RowResize,
        },
        Self {
            edge: ResizeEdge::Left,
            placement: Placement::Left,
            cursor: Cursor::ColResize,
        },
        Self {
            edge: ResizeEdge::Right,
            placement: Placement::Right,
            cursor: Cursor::ColResize,
        },
        Self {
            edge: ResizeEdge::TopLeft,
            placement: Placement::TopLeft,
            cursor: Cursor::NwseResize,
        },
        Self {
            edge: ResizeEdge::TopRight,
            placement: Placement::TopRight,
            cursor: Cursor::NeswResize,
        },
        Self {
            edge: ResizeEdge::BottomLeft,
            placement: Placement::BottomLeft,
            cursor: Cursor::NeswResize,
        },
        Self {
            edge: ResizeEdge::BottomRight,
            placement: Placement::BottomRight,
            cursor: Cursor::NwseResize,
        },
    ];

    /// 一条透明热区：按下即由平台开始缩放，边的两端让出角的位置。
    fn render(self, active: impl IntoReactive<bool>) -> AnyElement {
        let edge = px(EDGE);
        let corner = px(CORNER);
        let active = active.into_reactive();

        let placed = view()
            .absolute()
            .cursor(self.cursor)
            .window_resize(self.edge)
            .pointer_events(move || match active.get() {
                true => PointerEvents::Auto,

                false => PointerEvents::None,
            });

        let el = match self.placement {
            Placement::Top => placed.top_0().left(corner).right(corner).h(edge),

            Placement::Bottom => placed.bottom_0().left(corner).right(corner).h(edge),

            Placement::Left => placed.left_0().top(corner).bottom(corner).w(edge),

            Placement::Right => placed.right_0().top(corner).bottom(corner).w(edge),

            Placement::TopLeft => placed.top_0().left_0().size(corner),

            Placement::TopRight => placed.top_0().right_0().size(corner),

            Placement::BottomLeft => placed.bottom_0().left_0().size(corner),

            Placement::BottomRight => placed.bottom_0().right_0().size(corner),
        };

        el.into_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 与 nsh-core 的 `ResizeEdge` 的契约：每个方向正好一条热区，斜角沿自己的对角线缩放。
    #[test]
    fn every_resize_edge_of_the_platform_has_one_handle() {
        let cursor_at = |edge: ResizeEdge| {
            let mut handles = Resize::EDGES.iter().filter(|handle| handle.edge == edge);
            let handle = handles.next().expect("a handle");
            assert!(handles.next().is_none(), "one handle for {edge:?}");

            handle.cursor
        };

        assert_eq!(cursor_at(ResizeEdge::Top), Cursor::RowResize);
        assert_eq!(cursor_at(ResizeEdge::Bottom), Cursor::RowResize);
        assert_eq!(cursor_at(ResizeEdge::Left), Cursor::ColResize);
        assert_eq!(cursor_at(ResizeEdge::Right), Cursor::ColResize);
        assert_eq!(cursor_at(ResizeEdge::TopLeft), Cursor::NwseResize);
        assert_eq!(cursor_at(ResizeEdge::TopRight), Cursor::NeswResize);
        assert_eq!(cursor_at(ResizeEdge::BottomLeft), Cursor::NeswResize);
        assert_eq!(cursor_at(ResizeEdge::BottomRight), Cursor::NwseResize);
    }
}
