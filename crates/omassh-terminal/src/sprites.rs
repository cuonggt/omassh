//! Box-drawing and block characters drawn as rectangles instead of taken
//! from the font.
//!
//! A font draws `│` to its own ascent and descent, and a terminal row is
//! taller than that (the line height is 1.2 of it here), so a column of
//! them is a dashed line: tmux's pane borders, vim's split, every box a TUI
//! draws. Ghostty draws these itself for that reason, and so does herdr.
//! This is the common subset; doubles, dashes and arcs still come from the
//! font, and rounded corners are drawn square.

use gpui::{Bounds, Hsla, Pixels, Window, fill, point, px, size};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sprite {
    /// Line weights towards each edge: 0 none, 1 light, 2 heavy.
    Lines {
        left: u8,
        right: u8,
        up: u8,
        down: u8,
    },
    /// A rectangle in fractions of the cell, at an opacity (shades).
    Block {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        alpha: f32,
    },
    /// Quarter blocks: bit 1 upper left, 2 upper right, 4 lower left, 8 lower right.
    Quadrants(u8),
}

pub fn sprite(c: char) -> Option<Sprite> {
    let lines = |left, right, up, down| {
        Some(Sprite::Lines {
            left,
            right,
            up,
            down,
        })
    };
    let block = |x0, y0, x1, y1| {
        Some(Sprite::Block {
            x0,
            y0,
            x1,
            y1,
            alpha: 1.,
        })
    };
    match c as u32 {
        0x2500 => lines(1, 1, 0, 0),          // ─
        0x2501 => lines(2, 2, 0, 0),          // ━
        0x2502 => lines(0, 0, 1, 1),          // │
        0x2503 => lines(0, 0, 2, 2),          // ┃
        0x250C | 0x256D => lines(0, 1, 0, 1), // ┌ ╭
        0x250F => lines(0, 2, 0, 2),          // ┏
        0x2510 | 0x256E => lines(1, 0, 0, 1), // ┐ ╮
        0x2513 => lines(2, 0, 0, 2),          // ┓
        0x2514 | 0x2570 => lines(0, 1, 1, 0), // └ ╰
        0x2517 => lines(0, 2, 2, 0),          // ┗
        0x2518 | 0x256F => lines(1, 0, 1, 0), // ┘ ╯
        0x251B => lines(2, 0, 2, 0),          // ┛
        0x251C => lines(0, 1, 1, 1),          // ├
        0x2523 => lines(0, 2, 2, 2),          // ┣
        0x2524 => lines(1, 0, 1, 1),          // ┤
        0x252B => lines(2, 0, 2, 2),          // ┫
        0x252C => lines(1, 1, 0, 1),          // ┬
        0x2533 => lines(2, 2, 0, 2),          // ┳
        0x2534 => lines(1, 1, 1, 0),          // ┴
        0x253B => lines(2, 2, 2, 0),          // ┻
        0x253C => lines(1, 1, 1, 1),          // ┼
        0x254B => lines(2, 2, 2, 2),          // ╋
        0x2574 => lines(1, 0, 0, 0),          // ╴
        0x2575 => lines(0, 0, 1, 0),          // ╵
        0x2576 => lines(0, 1, 0, 0),          // ╶
        0x2577 => lines(0, 0, 0, 1),          // ╷
        0x2580 => block(0., 0., 1., 0.5),     // ▀
        n @ 0x2581..=0x2587 => block(0., 1. - (n - 0x2580) as f32 / 8., 1., 1.), // ▁..▇
        0x2588 => block(0., 0., 1., 1.),      // █
        n @ 0x2589..=0x258F => block(0., 0., (0x2590 - n) as f32 / 8., 1.), // ▉..▏
        0x2590 => block(0.5, 0., 1., 1.),     // ▐
        n @ 0x2591..=0x2593 => Some(Sprite::Block {
            x0: 0.,
            y0: 0.,
            x1: 1.,
            y1: 1.,
            alpha: (n - 0x2590) as f32 / 4.,
        }), // ░▒▓
        0x2594 => block(0., 0., 1., 1. / 8.), // ▔
        0x2595 => block(7. / 8., 0., 1., 1.), // ▕
        0x2596 => Some(Sprite::Quadrants(4)), // ▖
        0x2597 => Some(Sprite::Quadrants(8)), // ▗
        0x2598 => Some(Sprite::Quadrants(1)), // ▘
        0x2599 => Some(Sprite::Quadrants(1 | 4 | 8)),
        0x259A => Some(Sprite::Quadrants(1 | 8)),
        0x259B => Some(Sprite::Quadrants(1 | 2 | 4)),
        0x259C => Some(Sprite::Quadrants(1 | 2 | 8)),
        0x259D => Some(Sprite::Quadrants(2)),
        0x259E => Some(Sprite::Quadrants(2 | 4)),
        0x259F => Some(Sprite::Quadrants(2 | 4 | 8)),
        _ => None,
    }
}

/// The cell's text as a sprite, if it is a single character drawn as one.
pub fn of(text: &str) -> Option<Sprite> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => sprite(c),
        _ => None,
    }
}

/// Paints `sprite` filling `cell`, every edge on a whole device pixel so a
/// line meets the same line in the next cell exactly.
pub fn paint(sprite: Sprite, cell: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let scale = window.scale_factor();
    // In device pixels from here on.
    let x = (f32::from(cell.origin.x) * scale).round();
    let y = (f32::from(cell.origin.y) * scale).round();
    let w = (f32::from(cell.origin.x + cell.size.width) * scale).round() - x;
    let h = (f32::from(cell.origin.y + cell.size.height) * scale).round() - y;
    let mut rect = |x0: f32, y0: f32, x1: f32, y1: f32, color: Hsla| {
        if x1 > x0 && y1 > y0 {
            let b = Bounds::new(
                point(px(x0 / scale), px(y0 / scale)),
                size(px((x1 - x0) / scale), px((y1 - y0) / scale)),
            );
            window.paint_quad(fill(b, color));
        }
    };
    match sprite {
        Sprite::Lines {
            left,
            right,
            up,
            down,
        } => {
            let light = (w / 8.).round().max(1.);
            let thick = |weight: u8| if weight == 2 { light * 2. } else { light };
            // Where a line of this thickness runs, centred in the cell.
            let across = |t: f32, extent: f32| ((extent - t) / 2.).floor();
            let (hw, vw) = (thick(left.max(right)), thick(up.max(down)));
            let (hy, vx) = (y + across(hw, h), x + across(vw, w));
            if left > 0 {
                rect(x, hy, vx + vw.max(thick(left)), hy + thick(left), color);
            }
            if right > 0 {
                rect(vx, hy, x + w, hy + thick(right), color);
            }
            if up > 0 {
                rect(vx, y, vx + thick(up), hy + hw.max(thick(up)), color);
            }
            if down > 0 {
                rect(vx, hy, vx + thick(down), y + h, color);
            }
        }
        Sprite::Block {
            x0,
            y0,
            x1,
            y1,
            alpha,
        } => {
            let (bx0, by0) = ((x + x0 * w).round(), (y + y0 * h).round());
            let (bx1, by1) = ((x + x1 * w).round(), (y + y1 * h).round());
            rect(bx0, by0, bx1, by1, color.opacity(alpha));
        }
        Sprite::Quadrants(bits) => {
            let (mx, my) = ((x + w / 2.).round(), (y + h / 2.).round());
            for (bit, (x0, y0, x1, y1)) in [
                (1, (x, y, mx, my)),
                (2, (mx, y, x + w, my)),
                (4, (x, my, mx, y + h)),
                (8, (mx, my, x + w, y + h)),
            ] {
                if bits & bit != 0 {
                    rect(x0, y0, x1, y1, color);
                }
            }
        }
    }
}
