//! Pen tools and styles for the ink layer.
//!
//! Strokes are stored in *document* space (page points, scroll/zoom
//! independent), so they stay glued to the page while you pan and zoom.

use egui::Color32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// Fingers pan and pinch; nothing is drawn.
    Hand,
    Pen,
    Marker,
    Highlighter,
    /// A highlighter that refuses freehand: the drag covers *text rows*
    /// (bars the page's own text layer dictates), never an arbitrary path.
    SnapHighlighter,
    Line,
    Arrow,
    Rectangle,
    /// A true circle (never an oval).
    Circle,
    Triangle,
    Diamond,
    Star,
    Heart,
    Cloud,
    /// Removes any stroke the eraser touches.
    Eraser,
}

impl Tool {
    /// Tools that drag out one outline instead of drawing freehand.
    pub const SHAPES: [Tool; 9] = [
        Tool::Line,
        Tool::Arrow,
        Tool::Rectangle,
        Tool::Circle,
        Tool::Triangle,
        Tool::Diamond,
        Tool::Star,
        Tool::Heart,
        Tool::Cloud,
    ];

    pub fn is_shape(self) -> bool {
        Self::SHAPES.contains(&self)
    }

    pub fn draws(self) -> bool {
        self != Tool::Hand
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::Hand => "Hand",
            Tool::Pen => "Pen",
            Tool::Marker => "Marker",
            Tool::Highlighter => "Highlighter",
            Tool::SnapHighlighter => "Snap highlighter — text rows only",
            Tool::Line => "Line",
            Tool::Arrow => "Arrow",
            Tool::Rectangle => "Rectangle",
            Tool::Circle => "Circle",
            Tool::Triangle => "Triangle",
            Tool::Diamond => "Diamond",
            Tool::Star => "Star",
            Tool::Heart => "Heart",
            Tool::Cloud => "Cloud",
            Tool::Eraser => "Eraser",
        }
    }

    /// Small / medium / large, in screen points (for the eraser: radius).
    pub fn widths(self) -> [f32; 3] {
        match self {
            Tool::Hand => [0.0; 3],
            Tool::Pen => [1.5, 2.5, 4.0],
            Tool::Marker => [4.0, 7.0, 11.0],
            Tool::Highlighter | Tool::SnapHighlighter => [10.0, 16.0, 24.0],
            Tool::Line
            | Tool::Arrow
            | Tool::Rectangle
            | Tool::Circle
            | Tool::Triangle
            | Tool::Diamond
            | Tool::Star
            | Tool::Heart
            | Tool::Cloud => [1.5, 2.5, 4.0],
            Tool::Eraser => [10.0, 18.0, 30.0],
        }
    }
}

pub const PALETTE: [Color32; 8] = [
    Color32::BLACK,
    Color32::from_rgb(220, 38, 38),
    Color32::from_rgb(249, 115, 22),
    Color32::from_rgb(250, 204, 21),
    Color32::from_rgb(22, 163, 74),
    Color32::from_rgb(37, 99, 235),
    Color32::from_rgb(147, 51, 234),
    Color32::from_rgb(120, 120, 120),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkStyle {
    pub tool: Tool,
    pub color: Color32,
    /// 0 = small, 1 = medium, 2 = large.
    pub size: usize,
    /// Connect mode: shape points snap onto other shapes' anchor dots.
    pub snap: bool,
    last_draw: Tool,
    /// True while the ink palette is expanded over the page: the pen
    /// button opened it and "Done" has not been pressed yet. Strokes
    /// are suspended while it is up, so taps on the chips never leave
    /// stray marks on the page behind them.
    palette_open: bool,
}

impl Default for InkStyle {
    fn default() -> Self {
        Self {
            tool: Tool::Hand,
            color: PALETTE[5],
            size: 1,
            snap: false,
            last_draw: Tool::Pen,
            palette_open: false,
        }
    }
}

impl InkStyle {
    /// Pen button press. First press: bring back the tool that was in
    /// use and open the palette. Second press (palette already open,
    /// not yet "Done"): the user wants it gone — close palette AND the
    /// tool. Third state (drawing with palette closed): press opens
    /// the palette again to re-choose.
    pub fn pen_button(&mut self) {
        if self.tool == Tool::Hand {
            // Idle -> choose: restore the last tool and show the palette.
            self.tool = self.last_draw;
            self.palette_open = true;
        } else if self.palette_open {
            // Palette up, tool chosen: the same press counts as "put it
            // away" — no drawing happened with the palette covering the
            // page anyway.
            self.palette_open = false;
            self.tool = Tool::Hand;
        } else {
            // Drawing, palette closed: expand to re-choose.
            self.palette_open = true;
        }
    }

    /// "Done": close the palette and keep drawing with what was chosen.
    pub fn done(&mut self) {
        if self.tool != Tool::Hand {
            self.palette_open = false;
        }
    }

    /// True while the palette is expanded (strokes suspended).
    pub fn palette_open(&self) -> bool {
        self.palette_open
    }

    /// A drawing tool is active: pointer events on the page make ink,
    /// whether or not the palette is expanded — you can tap chips with
    /// one hand and keep annotating with the other. Presses that land ON
    /// the floating palette (or the ledges / keypad / OSK) are filtered
    /// out by the viewer through its blocked-rect list, not by closing
    /// the palette.
    pub fn drawing_enabled(&self) -> bool {
        self.tool.draws()
    }

    pub fn select(&mut self, tool: Tool) {
        // A black highlighter is just a blackout bar; start it yellow.
        if matches!(tool, Tool::Highlighter | Tool::SnapHighlighter) && self.color == Color32::BLACK
        {
            self.color = PALETTE[3];
        }
        self.tool = tool;
        if tool.draws() {
            self.last_draw = tool;
        }
    }

    /// Selected stroke width (or eraser radius) in screen points.
    pub fn width(&self) -> f32 {
        self.tool.widths()[self.size.min(2)]
    }

    /// Document-space width that displays at the selected size at this zoom.
    pub fn width_at_zoom(&self, zoom: f32) -> f32 {
        self.width() / zoom.max(0.1)
    }

    /// Highlighters are translucent so the text underneath stays readable.
    pub fn stroke_color(&self) -> Color32 {
        if self.tool == Tool::Highlighter || self.tool == Tool::SnapHighlighter {
            self.color.gamma_multiply(0.35)
        } else {
            self.color
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pen_button_cycles_idle_choose_reopen() {
        let mut s = InkStyle::default();
        assert!(!s.tool.draws());

        // Idle -> press: last tool back, palette open, and drawing is
        // live even with the palette up (presses on the palette itself
        // are filtered by the viewer, not by this gate).
        s.pen_button();
        assert_eq!(s.tool, Tool::Pen);
        assert!(s.palette_open());
        assert!(s.drawing_enabled(), "drawing stays live with palette open");

        // Done: palette closes, drawing continues.
        s.done();
        assert!(s.drawing_enabled());
        assert!(!s.palette_open());

        // Choose a different tool while expanded, then Done.
        s.pen_button();
        assert!(s.palette_open());
        s.select(Tool::Marker);
        s.done();
        assert_eq!(s.tool, Tool::Marker);
        assert!(s.drawing_enabled());

        // Palette open + press again = put it all away.
        s.pen_button();
        assert!(s.palette_open());
        s.pen_button();
        assert_eq!(s.tool, Tool::Hand);
        assert!(!s.palette_open());

        // Idle -> press restores the last chosen tool.
        s.pen_button();
        assert_eq!(s.tool, Tool::Marker);
    }

    #[test]
    fn eraser_keeps_its_tool_when_palette_reopens() {
        let mut s = InkStyle::default();
        s.pen_button();
        s.select(Tool::Eraser);
        s.done();
        s.pen_button();
        assert_eq!(s.tool, Tool::Eraser);
        assert!(s.palette_open());
    }

    #[test]
    fn widths_grow_with_size() {
        let drawing = [
            Tool::Pen,
            Tool::Marker,
            Tool::Highlighter,
            Tool::SnapHighlighter,
            Tool::Eraser,
        ];
        for t in drawing.into_iter().chain(Tool::SHAPES) {
            let w = t.widths();
            assert!(w[0] < w[1] && w[1] < w[2], "{t:?}");
        }
    }

    #[test]
    fn shape_tools_are_not_freehand() {
        assert!(Tool::Cloud.is_shape());
        assert!(Tool::Circle.is_shape());
        assert!(!Tool::Pen.is_shape());
        assert!(!Tool::Eraser.is_shape());
    }

    #[test]
    fn document_width_compensates_for_zoom() {
        let style = InkStyle {
            tool: Tool::Pen,
            ..Default::default()
        };
        let at_1x = style.width_at_zoom(1.0);
        let at_4x = style.width_at_zoom(4.0);
        assert!((at_1x - style.width()).abs() < f32::EPSILON);
        assert!((at_4x * 4.0 - style.width()).abs() < f32::EPSILON);
    }

    #[test]
    fn highlighter_is_translucent_and_not_black() {
        let mut s = InkStyle {
            color: Color32::BLACK,
            ..Default::default()
        };
        s.select(Tool::Highlighter);
        assert_ne!(s.color, Color32::BLACK);
        assert!(s.stroke_color().a() < 255);
    }

    #[test]
    fn snap_highlighter_is_translucent_and_not_a_shape() {
        let mut s = InkStyle {
            color: Color32::BLACK,
            ..Default::default()
        };
        s.select(Tool::SnapHighlighter);
        // Same marker treatment as the freehand highlighter.
        assert_ne!(s.color, Color32::BLACK);
        assert!(s.stroke_color().a() < 255);
        assert!(s.drawing_enabled());
        assert!(!Tool::SnapHighlighter.is_shape());
    }
}
