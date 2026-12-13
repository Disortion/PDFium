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
    Line,
    Rectangle,
    Ellipse,
    /// Removes any stroke the eraser touches.
    Eraser,
}

impl Tool {
    pub fn draws(self) -> bool {
        self != Tool::Hand
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::Hand => "Hand",
            Tool::Pen => "Pen",
            Tool::Marker => "Marker",
            Tool::Highlighter => "Highlighter",
            Tool::Line => "Line",
            Tool::Rectangle => "Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Eraser => "Eraser",
        }
    }

    /// Small / medium / large, in screen points (for the eraser: radius).
    pub fn widths(self) -> [f32; 3] {
        match self {
            Tool::Hand => [0.0; 3],
            Tool::Pen => [1.5, 2.5, 4.0],
            Tool::Marker => [4.0, 7.0, 11.0],
            Tool::Highlighter => [10.0, 16.0, 24.0],
            Tool::Line => [1.5, 2.5, 4.0],
            Tool::Rectangle | Tool::Ellipse => [1.5, 2.5, 4.0],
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
    last_draw: Tool,
}

impl Default for InkStyle {
    fn default() -> Self {
        Self {
            tool: Tool::Hand,
            color: PALETTE[5],
            size: 1,
            last_draw: Tool::Pen,
        }
    }
}

impl InkStyle {
    /// Toolbar pen button: leave drawing mode, or come back to the tool
    /// that was in use.
    pub fn toggle(&mut self) {
        if self.tool.draws() {
            self.last_draw = self.tool;
            self.tool = Tool::Hand;
        } else {
            self.tool = self.last_draw;
        }
    }

    pub fn select(&mut self, tool: Tool) {
        // A black highlighter is just a blackout bar; start it yellow.
        if tool == Tool::Highlighter && self.color == Color32::BLACK {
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
        if self.tool == Tool::Highlighter {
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
    fn toggle_returns_to_last_tool() {
        let mut s = InkStyle::default();
        assert!(!s.tool.draws());
        s.toggle();
        assert_eq!(s.tool, Tool::Pen);
        s.select(Tool::Marker);
        s.toggle();
        assert_eq!(s.tool, Tool::Hand);
        s.toggle();
        assert_eq!(s.tool, Tool::Marker);
    }

    #[test]
    fn widths_grow_with_size() {
        for t in [
            Tool::Pen,
            Tool::Marker,
            Tool::Highlighter,
            Tool::Line,
            Tool::Rectangle,
            Tool::Ellipse,
            Tool::Eraser,
        ] {
            let w = t.widths();
            assert!(w[0] < w[1] && w[1] < w[2], "{t:?}");
        }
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
}
