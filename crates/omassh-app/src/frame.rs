//! The edge of the window and its buttons, where nobody else draws them.
//!
//! macOS and Windows frame every window. On Linux the desktop decides: GNOME
//! leaves it to the program, most others do too when asked, and a tiling one
//! draws what little it wants itself. The app has a header of its own, so it
//! always asks, and then draws what it was left with.
use crate::theme::*;
use gpui::{prelude::*, *};

/// How far the shadow reaches. The mouse resizes the window from there.
const SHADOW: f32 = 12.;
const RADIUS: f32 = 11.;
/// How much of an edge belongs to the corner at its end.
const CORNER: f32 = 14.;

/// What the shadow takes from each side of the window. Nothing where the
/// window touches the screen's edge or its neighbour.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub ours: bool,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Frame {
    pub fn of(window: &mut Window) -> Self {
        let frame = Self::new(window.window_decorations());
        if frame.ours {
            window.set_client_inset(px(SHADOW));
        }
        frame
    }

    pub fn new(decorations: Decorations) -> Self {
        let Decorations::Client { tiling } = decorations else {
            return Self::default();
        };
        let free = |tiled: bool| if tiled { 0. } else { SHADOW };
        Self {
            ours: true,
            left: free(tiling.left),
            right: free(tiling.right),
            top: free(tiling.top),
            bottom: free(tiling.bottom),
        }
    }

    /// The buttons for each end of the header.
    pub fn buttons(self, window: &Window, cx: &App) -> [Vec<WindowButton>; 2] {
        use WindowButton::*;
        let all = vec![Minimize, Maximize, Close];
        if cfg!(windows) {
            return [vec![], all];
        }
        if !self.ours {
            return [vec![], vec![]];
        }
        let can = window.window_controls();
        let offered = |button: &WindowButton| match button {
            Minimize => can.minimize,
            Maximize => can.maximize,
            Close => true,
        };
        let sides = cx.button_layout().map_or([vec![], all], |layout| {
            [layout.left, layout.right].map(|side| side.into_iter().flatten().collect())
        });
        sides.map(|side: Vec<_>| side.into_iter().filter(offered).collect())
    }

    /// Follows the window's own corners. Children are only ever clipped to a
    /// rectangle, so whatever covers the whole window has to do this itself.
    pub fn round<E: Styled>(self, element: E) -> E {
        let at = |one: f32, other: f32| px(if one > 0. && other > 0. { RADIUS } else { 0. });
        element
            .rounded_tl(at(self.top, self.left))
            .rounded_tr(at(self.top, self.right))
            .rounded_bl(at(self.bottom, self.left))
            .rounded_br(at(self.bottom, self.right))
    }

    /// Puts the shadow around the window's contents, and the mouse on it.
    pub fn around(self, content: Div, c: Colors) -> Div {
        if self == Self::default() {
            return content.size_full();
        }
        let content = self
            .round(content)
            .absolute()
            .left(px(self.left))
            .right(px(self.right))
            .top(px(self.top))
            .bottom(px(self.bottom))
            .shadow(vec![
                BoxShadow::new(px(0.), px(0.), rgb(c.line).into()).spread_radius(px(1.)),
                BoxShadow::new(px(0.), px(2.), rgba(0x00000059).into())
                    .blur_radius(px(SHADOW - 4.)),
            ]);
        let mut frame = div().relative().size_full().child(content);
        for (edge, cursor, strips) in self.edges() {
            for strip in strips {
                frame = frame.child(strip.absolute().cursor(cursor).on_mouse_down(
                    MouseButton::Left,
                    move |_, window, cx| {
                        cx.stop_propagation();
                        window.start_window_resize(edge);
                    },
                ));
            }
        }
        frame
    }

    fn edges(self) -> Vec<(ResizeEdge, CursorStyle, Vec<Div>)> {
        use CursorStyle::*;
        let Self {
            left: l,
            right: r,
            top: t,
            bottom: b,
            ..
        } = self;
        let mut edges = vec![];
        for (free, edge, cursor, strip) in [
            (t, ResizeEdge::Top, ResizeUpDown, div().top_0().h(px(t))),
            (
                b,
                ResizeEdge::Bottom,
                ResizeUpDown,
                div().bottom_0().h(px(b)),
            ),
        ] {
            if free > 0. {
                edges.push((edge, cursor, vec![strip.left_0().right_0()]));
            }
        }
        for (free, edge, strip) in [
            (l, ResizeEdge::Left, div().left_0().w(px(l))),
            (r, ResizeEdge::Right, div().right_0().w(px(r))),
        ] {
            if free > 0. {
                edges.push((edge, ResizeLeftRight, vec![strip.top_0().bottom_0()]));
            }
        }
        // The corners last, over the ends of the edges they join.
        for (up, across, edge, cursor) in [
            (t, l, ResizeEdge::TopLeft, ResizeUpLeftDownRight),
            (t, r, ResizeEdge::TopRight, ResizeUpRightDownLeft),
            (b, l, ResizeEdge::BottomLeft, ResizeUpRightDownLeft),
            (b, r, ResizeEdge::BottomRight, ResizeUpLeftDownRight),
        ] {
            if up > 0. && across > 0. {
                let place = |strip: Div| {
                    let strip = match edge {
                        ResizeEdge::TopLeft | ResizeEdge::TopRight => strip.top_0(),
                        _ => strip.bottom_0(),
                    };
                    match edge {
                        ResizeEdge::TopLeft | ResizeEdge::BottomLeft => strip.left_0(),
                        _ => strip.right_0(),
                    }
                };
                edges.push((
                    edge,
                    cursor,
                    vec![
                        place(div().w(px(across + CORNER)).h(px(up))),
                        place(div().w(px(across)).h(px(up + CORNER))),
                    ],
                ));
            }
        }
        edges
    }
}
