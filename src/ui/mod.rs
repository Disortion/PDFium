//! Edge-inspired UI. Modules:
//!
//! * [`theme`] — the color/sizing tokens (Edge chrome palette).
//! * [`filepicker`] — in-app file browser (Android has no native dialog).
//! * [`filedialog`] — native desktop open-file dialog, off the UI thread.
//! * [`ink`] / [`inkbar`] — pen tools, colours, and the bar that edits them.
//! * [`font`] — font loading incl. Noto Sans Arabic for RTL UI strings.
//! * [`viewer`] — the PDF canvas: scroll, zoom, tile scheduling, ink.
//! * [`toolbar`] — top bar (page box, zoom, search, print…).
//! * [`sidebar`] — thumbnails + search results panel.
//! * [`gestures`] — StarBoard/touch handling: pan, pinch, two-finger,
//!   pen-with-barrel, palm rejection.

pub mod filedialog;
pub mod filepicker;
pub mod font;
pub mod gestures;
pub mod icons;
pub mod ink;
pub mod inkbar;
pub mod sidebar;
pub mod theme;
pub mod toolbar;
pub mod viewer;

pub use viewer::Viewer;
