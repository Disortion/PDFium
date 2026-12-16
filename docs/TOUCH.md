# Touch & StarBoard guide

ButterPDF is tuned for interactive whiteboards and other large touch
surfaces, with StarBoard boards as the reference hardware.

## Why it feels right on a whiteboard

| Problem on IWBs | What ButterPDF does |
| --- | --- |
| IR touch frames jitter | Per-contact **one-euro filtering** — smooth lines with low lag (adaptive dt). |
| Palm lands while writing | **Palm rejection**: a second *wide* contact during a stroke is ignored. |
| Fat fingers, small buttons | Every toolbar target is ≥48 CSS-px; toolbar height sized for reachability at the bottom-adjacent band. |
| Cheap integrated GPUs | OpenGL (glow) renderer, tiny per-frame uploads (tiles), no post-processing passes. |
| Users walk up mid-presentation | Instant cold start (single exe + one DLL), auto-remembers window size, theme, last scroll position per file. |
| Pen vs finger ambiguity | Pointer events are classified; pen draws ink (pressure-sensitive), fingers pan/zoom. |

## Gestures

| Gesture | Action |
| --- | --- |
| Drag in hand mode or from the gray margin | Pan |
| Drag on a PDF page in drawing mode | Ink |
| Line / arrow / rectangle / circle / triangle / diamond / star / heart / cloud tools | Drag out a line or outline shape |
| Connect toggle (ink palette) | Shows dots on drawn shapes; line ends and shape corners snap onto them |
| Undo / redo buttons (top strip) | Step the ink back or forward (Ctrl+Z / Ctrl+Y) |
| Two-finger pinch | Zoom about the pinch center (10%–600%) |
| Two-finger drag | Pan (small dead zone, damped, one update per frame; never zooms unless the fingers clearly spread or pinch) |
| Tap | Follow link / select |
| Double tap | (reserved) |
| Long press (~0.5s) | (reserved) |
| StarBoard pen | Ink annotation with pressure |

Ink and eraser widths are compensated for the current zoom, so their selected
size remains consistent on screen when starting a stroke or erasing. Existing
strokes remain attached to the page and scale with it.
Closing with unsaved annotations offers Save, Discard, or Cancel. Save writes
the annotation data to a `.butterpdf.json` companion file next to the PDF (or
app-private storage for PDFs shared into Android); sidecars written by
pre-rename versions (`.pdfium.json`) still load.

Zoom *snaps* to ~1.25× steps a moment after you release the pinch, so the
page re-rasterizes once (crisp) instead of continuously (blurry then
crisp then blurry...). During the pinch you always see the scaled
previous tiles — zero hitches — then the new-resolution tiles replace
them. At a steady zoom, newly exposed rows render within the same frame
(MuPDF keeps up), so scrolling stays crisp and never shows upscaled
placeholders; only a fast fling or a slow device falls back to them.

## StarBoard specifics

- The app is a plain Win32/OpenGL window — it inherits the StarBoard
  driver's touch/pen mapping with no special integration needed.
- If your board exposes the pen as a mouse (older StarBoard drivers do),
  annotation still works: press-and-drag draws ink.
- Recommended projector/panel DPI: run Windows at 100%–150% scaling; the
  UI scales with the system DPI automatically.
- Startup from USB or a network share is supported (portable build) —
  nothing is written outside the user profile.

## Tuning

All touch constants live in `src/ui/gestures.rs` (`GestureConfig`):

- `tap_window` — max seconds for a tap
- `tap_slack` — px a finger may wander and still count as a tap
- `palm_radius` — contact radius above which a second contact is a palm
- `min_cutoff` / `beta` — one-euro filter: smoothness vs latency tradeoff

If your board's line is too laggy, raise `beta`; if it wiggles, lower it
and/or lower `min_cutoff`.

## Accessibility & keyboard

Keyboard parity for the projector-less case: `Ctrl+O`, `Ctrl+F`,
`Ctrl+Plus/−`, `PgUp/PgDn`, `Esc`. All controls are reachable by Tab.
