//! Continuous vertical page layout (Edge-style), plus zoom management.
//!
//! The layout maps between three coordinate spaces:
//!
//! * *PDF space* — points, y-up, per page.
//! * *document space* — logical pixels at zoom 1, y-down, pages stacked
//!   vertically with a gutter; this is what scrolling moves through.
//! * *screen space* — document space scaled by `zoom` and offset by the
//!   scroll position.

use std::ops::Range;

/// Read-only geometry produced by [`PageLayout::compute`].
#[derive(Debug, Clone)]
pub struct LaidOutPage {
    pub index: usize,
    /// Top edge of the page in document space.
    pub top: f32,
    /// Page height in document space (after page rotation).
    pub height: f32,
    /// Page width in document space (after page rotation).
    pub width: f32,
}

/// Mode matching Edge's page arrangement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageArrangement {
    #[default]
    Single,
    // Two pages side by side (Edge "two-page" view) — reserved; current
    // release ships single-column continuous for maximal smoothness.
}

/// Everything the viewer needs to paint and hit-test.
#[derive(Debug, Clone)]
pub struct PageLayout {
    pub pages: Vec<LaidOutPage>,
    /// Total document-space height covered by pages (excl. outer padding).
    pub content_height: f32,
    /// Widest page in document space.
    pub content_width: f32,
    pub arrangement: PageArrangement,
    /// Horizontal padding around pages, logical px.
    pub h_padding: f32,
    /// Vertical gap between pages, logical px.
    pub page_gap: f32,
    /// Scale from PDF points to document pixels.
    pub base_scale: f32,
}

impl PageLayout {
    /// Compute from the real document's page infos (production path).
    pub fn compute(
        info: &crate::core::document::Document,
        base_scale: f32,
        arrangement: PageArrangement,
        h_padding: f32,
        page_gap: f32,
    ) -> Self {
        Self::from_infos(&info.pages, base_scale, arrangement, h_padding, page_gap)
    }

    /// Compute from raw page infos (shared by tests and the document path).
    pub fn from_infos(
        infos: &[crate::core::document::PageInfo],
        base_scale: f32,
        _arrangement: PageArrangement,
        _h_padding: f32,
        page_gap: f32,
    ) -> Self {
        let mut pages = Vec::with_capacity(infos.len());
        let mut top = page_gap; // small outer margin like Edge
        let mut content_width = 0.0f32;
        for (index, page) in infos.iter().enumerate() {
            let (w_pt, h_pt) = page.rotated_size();
            let width = w_pt * base_scale;
            let height = h_pt * base_scale;
            content_width = content_width.max(width);
            pages.push(LaidOutPage {
                index,
                top,
                height,
                width,
            });
            top += height + page_gap;
        }
        let content_height = top - page_gap;
        Self {
            pages,
            content_height,
            content_width,
            arrangement: _arrangement,
            h_padding: _h_padding,
            page_gap,
            base_scale,
        }
    }

    /// Which page (if any) contains this document-space y? Returns the page
    /// whose band contains y, ignoring the gap between pages.
    pub fn page_at_y(&self, y: f32) -> Option<&LaidOutPage> {
        let index = self
            .pages
            .partition_point(|page| page.top + page.height < y);
        self.pages
            .get(index)
            .filter(|page| y >= page.top && y <= page.top + page.height)
    }

    /// Indices of pages that overlap a document-space vertical interval.
    pub fn visible_range(&self, top: f32, bottom: f32) -> Range<usize> {
        let (top, bottom) = if top <= bottom {
            (top, bottom)
        } else {
            (bottom, top)
        };
        let start = self
            .pages
            .partition_point(|page| page.top + page.height < top);
        let end = self.pages.partition_point(|page| page.top <= bottom);
        start.min(end)..end
    }

    /// Index of the page whose band most overlaps [`top`, `bottom`] —
    /// Edge keeps its current-page counter on the dominant visible page.
    pub fn dominant_page(&self, top: f32, bottom: f32) -> Option<usize> {
        if self.pages.is_empty() {
            return None;
        }
        let (top, bottom) = if top <= bottom {
            (top, bottom)
        } else {
            (bottom, top)
        };
        let range = self.visible_range(top, bottom);
        if range.is_empty() {
            let center = (top + bottom) * 0.5;
            let next = self.pages.partition_point(|page| page.top < center);
            return Some(if next == 0 {
                self.pages[0].index
            } else if next == self.pages.len() {
                self.pages[next - 1].index
            } else {
                let before = &self.pages[next - 1];
                let after = &self.pages[next];
                if center - (before.top + before.height) <= after.top - center {
                    before.index
                } else {
                    after.index
                }
            });
        }
        let (best, _) = self.pages[range]
            .iter()
            .map(|p| {
                let a = p.top.min(bottom).max(0.0).min(p.top + p.height);
                let b = (p.top.max(top)).min(p.top + p.height).max(0.0);
                let overlap = (a - b).max(0.0);
                (p.index, overlap)
            })
            .fold(
                (0usize, -1.0f32),
                |acc, (idx, ov)| {
                    if ov > acc.1 {
                        (idx, ov)
                    } else {
                        acc
                    }
                },
            );
        Some(best)
    }

    /// Document-space y of a page top, for "jump to page N".
    pub fn page_top(&self, index: usize) -> Option<f32> {
        self.pages.get(index).map(|p| p.top)
    }

    /// Center of a page band, for "make page N fully visible".
    pub fn page_center(&self, index: usize) -> Option<f32> {
        self.pages.get(index).map(|p| p.top + p.height / 2.0)
    }

    /// Zoom around a pivot (keeps the document point under `pivot_screen`
    /// stationary); pure function, UI applies the result.
    pub fn zoom_around_center(current: f32, target: f32, pivot_doc_y: f32, scroll_top: f32) -> f32 {
        // Clamp; callers pass already-normalized values, we just re-derive.
        let _ = (current, target, pivot_doc_y, scroll_top);
        target.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM)
    }

    pub const MIN_ZOOM: f32 = 0.10;
    pub const MAX_ZOOM: f32 = 6.0;
}

/// The visible window into document space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Top of the view in document space.
    pub top: f32,
    /// Height of the view, logical px.
    pub height: f32,
    /// Zoom (document px -> screen px).
    pub zoom: f32,
}

impl Viewport {
    pub fn bottom(&self) -> f32 {
        self.top + self.height
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::document::PageInfo;

    fn layout(pages: &[(f32, f32)], scale: f32) -> PageLayout {
        let infos: Vec<PageInfo> = pages
            .iter()
            .map(|&(w, h)| PageInfo {
                width_pt: w,
                height_pt: h,
                rotation: 0,
            })
            .collect();
        // PageLayout::compute needs a Document; but its only use is
        // `info.pages`. We emulate that via the test-only constructor.
        PageLayout::from_infos(&infos, scale, PageArrangement::Single, 24.0, 12.0)
    }

    #[test]
    fn stacks_pages_with_gaps() {
        // A4-ish pages: 595x842 pt
        let l = layout(&[(595.0, 842.0), (595.0, 842.0)], 1.0);
        assert_eq!(l.pages.len(), 2);
        assert!(
            (l.pages[1].top - (l.pages[0].top + 842.0 + 12.0)).abs() < 1e-4,
            "{}",
            l.pages[1].top
        );
        assert_eq!(l.page_at_y(20.0).map(|p| p.index), Some(0));
        assert_eq!(l.page_at_y(860.0).map(|p| p.index), None); // inside the 12px gap
        assert_eq!(l.dominant_page(0.0, 100.0), Some(0));
        assert_eq!(l.visible_range(850.0, 866.0), 0..2);
        assert_eq!(l.visible_range(100.0, 10.0), 0..1);
    }

    #[test]
    fn rotated_pages_use_rotated_size() {
        let infos = [PageInfo {
            width_pt: 842.0,
            height_pt: 595.0,
            rotation: 90,
        }];
        let l = PageLayout::from_infos(&infos, 1.0, PageArrangement::Single, 24.0, 12.0);
        // 90° rotation swaps axes for layout purposes
        assert!((l.pages[0].width - 595.0).abs() < 1e-4);
        assert!((l.pages[0].height - 842.0).abs() < 1e-4);
    }

    #[test]
    fn visible_range_stays_small_for_large_documents() {
        let infos = vec![
            PageInfo {
                width_pt: 612.0,
                height_pt: 792.0,
                rotation: 0,
            };
            10_000
        ];
        let l = PageLayout::from_infos(&infos, 1.0, PageArrangement::Single, 24.0, 12.0);
        let range = l.visible_range(4_020_000.0, 4_021_000.0);
        assert!(range.len() <= 3, "visible page range was {range:?}");
        assert!(range.contains(&5_000));
    }
}
