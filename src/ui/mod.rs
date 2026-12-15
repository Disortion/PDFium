//! Edge-inspired UI. Modules:
//!
//! * [`theme`] — the color/sizing tokens (Edge chrome palette).
//! * [`filepicker`] — in-app file browser (Android has no native dialog).
//! * [`filedialog`] — native desktop open-file dialog, off the UI thread.
//! * [`ink`] / [`inkbar`] — pen tools, colours, and the chip palette the
//!   left ledge shows while a tool is active.
//! * [`shapes`] — outlines for the line, arrow, circle, cloud and other
//!   shape tools.
//! * [`font`] — font loading incl. Noto Sans Arabic for RTL UI strings.
//! * [`viewer`] — the PDF canvas: scroll, zoom, tile scheduling, ink.
//! * [`toolbar`] — top strip plus the two bottom ledges (ink docks left,
//!   navigation docks right).
//! * [`tabs`] — the document-tab strip (shown with 2+ open PDFs).
//! * [`osk`] — on-screen Arabic/Latin keyboard for the find field.
//! * [`sidebar`] — thumbnails + search results panel.
//! * [`gestures`] — StarBoard/touch handling: pan, pinch, two-finger,
//!   pen-with-barrel, palm rejection.
//! * [`icons`] / [`lucide`] — Lucide icon geometry, stroked as polylines.

pub mod filedialog;
pub mod filepicker;
pub mod font;
pub mod gestures;
pub mod icons;
pub mod ink;
pub mod inkbar;
pub mod lucide;
pub mod osk;
pub mod shapes;
pub mod sidebar;
pub mod tabs;
pub mod theme;
pub mod toolbar;
pub mod viewer;

pub use viewer::Viewer;
