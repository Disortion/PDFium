# Architecture

PDFium (the app) is a thin, fast shell around PDFium (the engine — Chrome's
PDF stack). Everything heavy happens inside the engine or on worker
threads; the UI thread never blocks on rendering.

```
┌────────────────────────────────────────────────────────────┐
│ entry points (one per platform)                             │
│   main.rs            ─ desktop: eframe window, env_logger   │
│   platform_android.rs─ android_main + JNI intent/library    │
│                      glue; compiled only on Android         │
│                                                             │
│ app.rs ─ the shared egui app (toolbar/tabs/viewer/...)        │
│   ├── Tab ─ one open PDF: viewer, find state, its loader;   │
│   │   parked tabs sleep (see Viewer::pause)                  │
│   ├── ui::toolbar ── Edge-style toolbar                     │
│   ├── ui::tabs ──── document-tab strip (2+ open PDFs)       │
│   ├── ui::viewer  ── scrollable canvas, tile painter,      │
│   │                 ink overlay, search highlights         │
│   ├── ui::sidebar ─ search results (RTL-aware list)        │
│   ├── ui::gestures── multi-touch/pen state machine         │
│   └── ui::theme   ─ four saved color palettes              │
│                                                             │
│   core::document  ─ page tree, rotation, lazy page info    │
│   core::layout    ─ scroll positions, zoom, page geometry   │
│   core::tile      ─ TileKey grid + LRU cache               │
│   core::render    ─ worker pool: jobs in, RGBA tiles out   │
│   core::library   ─ runtime pdfium.so/dll discovery        │
│                                                             │
│   search / text   ─ extraction, BiDi, Arabic normalization │
└────────────────────────────────────────────────────────────┘
```

## Runtime library loading

`core::library` probes, in order: `PDFIUM_LIBRARY` env var →
(`<exe_dir>` on desktop / `nativeLibraryDir` on Android) → repo `.vendor/`
(dev/CI convenience) → system loader. Because the engine
is dlopen'd at runtime rather than linked, the build needs no SDK, and the
installed footprint is just the exe plus one DLL — no services, no
registry, nothing requiring elevation.

## Android

The same crate is built as a `cdylib`; the APK contains
`libpdfium_viewer.so` + `libpdfium.so` and zero Java code. Entry is the
framework's `NativeActivity` → `android-activity` crate → our
`android_main`, which resolves `nativeLibraryDir` over JNI, streams any
launch-intent PDF through `ContentResolver` into persistent private storage, and
hands off to the same `app.rs`. See [ANDROID.md](ANDROID.md).

## Tiled rendering pipeline

1. `ui::viewer` computes the visible rectangle in document space.
2. The visible area is covered by tiles (squares of at most `TILE_PX`
   device pixels) at the *snapped* scale step (see below).
3. Missing tiles are requested from the render pool (bounded MPMC queue
   via flume); the pool renders them with pdfium into RGBA buffers and
   returns them through a channel.
4. The viewer uploads finished tiles as egui textures, keeps the previous
   texture alive for one frame (no flash), and ages stale ones out of the
   LRU by a memory budget (bytes), not a count.
5. Scale *snapping*: zoom levels quantize to ~1.25× steps so pans don't
   re-rasterize; while pinching, old tiles paint scaled until the new
   step's tiles arrive, which keeps the gesture perfectly smooth.

Why tiles instead of full pages: peak memory stays flat regardless of page
size (engineering drawings included), and the GPU upload cost per frame is
tiny. The LRU budget can be tuned by editing the byte budget in
`core::tile`.

## Instant pages, tabs and idle cost

Three policies on top of the tile pipeline keep the app feeling instant
without ever spending memory it cannot afford:

- **Whole-page prefetch** — after the visible band is scheduled, the
  viewer submits *every* tile of the next page (then the previous one)
  at the current scale step, last in the priority order (previews →
  visible → prefetch), so workers only chew on it while otherwise idle.
  A page is prefetched only when its upper-bound byte cost fits in the
  cache's remaining headroom, which both prevents eviction churn and
  makes the memory governor's pressure levels stop prefetch naturally.
  A page turn then lands on tiles that are already cached.
- **Document tabs** — each open PDF owns a `Tab` (viewer + find state +
  loader). Switching to another tab calls `Viewer::pause`: wanted-tiles
  is emptied (workers skip whatever is still queued), GPU textures are
  dropped, and the tile cache is trimmed to
  `memory::BACKGROUND_TILE_BUDGET` (a few MiB that keep the last pages
  warm for an instant return). The active tab gets the governor's full
  budget; pressure re-trims parked tabs too.
- **Repaint only when moving** — the app repaints continuously solely
  while something animates (zoom easing, page-turn easing, flings, a
  live stroke), renders (tiles in flight), loads (a tab's loader or a
  pending search) or shows a native dialog; otherwise the screen sleeps
  between input events. On a shared board that is the difference
  between a warm and a cold machine at the end of a lesson.

## Input pipeline (touch/pen)

`ui::gestures` is a small state machine fed by egui events:

- **Contacts** (fingers) are tracked with per-contact one-euro filters —
  jitter on cheap IR touch frames (typical for whiteboards) disappears,
  while latency stays low because the filter's dt adapts.
- One moving contact = tap/long-press tracking; two = pinch-zoom +
  two-finger pan; a *wide* second contact arriving mid-stroke is treated
  as palm and rejected.
- **Pen** pointer events (StarBoard stylus) draw an `InkStroke` with
  pressure, rendered as an overlay above the page; `PenUp` hands the
  finished stroke to the viewer.

See [TOUCH.md](TOUCH.md) for the StarBoard-specific tuning knobs.

## Text & search

Extraction (`search::extract_page_text`) pulls logical-order chars plus
per-char tight bounds from the engine. Matching (`search::find_in_page`)
works on `Vec<char>` — never byte offsets, because Arabic letters are
multi-byte — over a normalized form of both sides:

- NFC, then strip harakat (064B–065F), superscript alef, tatweel;
  whitespace collapses to single spaces.
- Presentation forms (FE70–FEFF isolated/final/initial/medial glyph
  variants baked by some producers) fold back to base letters.
- Case-fold both sides.
- Purely-RTL queries additionally run the reversed needle, because
  visual-order files store RTL words mirrored; direct matches win over
  overlapping reversed ones.

Hits carry char spans that index the per-char boxes, so highlights are
exact even across diacritics. Snippets stay in logical order — egui runs
the Unicode BiDi algorithm at paint time.

## Threads

- **UI thread** — egui immediate-mode UI, tile texture management, input.
- **Render workers** — a fixed pool; each job renders one tile of one
  page at one scale step. Bounded queue: overload degrades to "some
  tiles late", never "UI frozen".
- **Search** — one-shot per-page work happens on a worker; the sidebar
  consumes hits progressively.

Shared state is `parking_lot` mutexes and flume channels only; no async
runtime, no unsafe.

## Build & packaging

- `build.rs` embeds the window icon + VERSIONINFO (Windows) and fetches
  binary assets on first build (fonts/icons) — the repo stays text-only.
- CI (`.github/workflows/ci.yml`): fmt + clippy, unit & integration tests
  on Ubuntu and Windows against the real engine.
- Release (`release.yml`): on `v*` tags builds the three deliverables —
  portable zip, per-user MSI (WiX), per-user setup exe (Inno Setup) —
  and publishes a GitHub Release with them.
