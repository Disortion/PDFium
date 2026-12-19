//! Window host: event loop, surface, clipboard, input method and the bridge
//! to screen readers. Draws only when something changes; an idle window uses
//! no CPU or GPU time.

use std::collections::VecDeque;
use std::io::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, NamedKey};
use winit::window::Theme as WinitTheme;
use winit::window::{CursorIcon, Window, WindowId};

use crate::color::Color;
use crate::context::{Context, Cursor, HostCommand, Waker};
use crate::geometry::{Rect, vec2};
pub use crate::gpu::{FrameStats, Quality};
use crate::gpu::{Gpu, Renderer};
use crate::input::{Event, FingerPhase, Key, Modifiers};

/// Timings of recent frames, passed to [`App::update`].
///
/// `ui_ms`, `encode_ms`, `interval_ms` and `gpu.gpu_ms` are smoothed over
/// many frames, which suits a readout. To find a hitch, look at [`Self::last`]
/// and [`Self::peak`], or set the environment variable `RUST_GLASS_TRACE` to a
/// file name to have every frame written there.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameInfo {
    /// Time spent in UI code and building the draw list, in milliseconds.
    pub ui_ms: f32,
    /// Time spent sending the frame to the GPU, in milliseconds.
    pub encode_ms: f32,
    /// What the renderer did.
    pub gpu: FrameStats,
    /// Time between frames while animating, in milliseconds.
    pub interval_ms: f32,
    /// The last frame, not smoothed.
    pub last: FrameTimes,
    /// The slowest values of the frames in the last two seconds.
    pub peak: FrameTimes,
}

/// Timings of one frame, or the largest of several. See [`FrameInfo`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameTimes {
    /// Time in UI code and building the draw list, in milliseconds.
    pub ui_ms: f32,
    /// Time sending the frame to the GPU, in milliseconds.
    pub encode_ms: f32,
    /// GPU time in milliseconds, where the GPU can measure it. The GPU
    /// reports it a frame or two late.
    pub gpu_ms: Option<f32>,
    /// Time since the frame before, in milliseconds. 0 after an idle gap.
    pub interval_ms: f32,
}

impl FrameTimes {
    fn max(self, o: FrameTimes) -> FrameTimes {
        FrameTimes {
            ui_ms: self.ui_ms.max(o.ui_ms),
            encode_ms: self.encode_ms.max(o.encode_ms),
            gpu_ms: match (self.gpu_ms, o.gpu_ms) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            },
            interval_ms: self.interval_ms.max(o.interval_ms),
        }
    }
}

/// The largest timings of the last two seconds.
#[derive(Default)]
pub(crate) struct Peaks(VecDeque<(f64, FrameTimes)>);

impl Peaks {
    pub(crate) fn add(&mut self, time: f64, t: FrameTimes) -> FrameTimes {
        self.0.push_back((time, t));
        while self.0.front().is_some_and(|(at, _)| time - at > 2.0) {
            self.0.pop_front();
        }
        self.0.iter().fold(FrameTimes::default(), |m, (_, t)| m.max(*t))
    }
}

/// Your application. [`run`] calls it to draw each frame.
pub trait App {
    /// Called once, before the first frame. Load images here.
    fn setup(&mut self, _ctx: &mut Context) {}
    /// Called after the renderer had to be built anew — its GPU textures
    /// are empty, so images added through [`Context::add_image`] are gone
    /// and must be added again (the glyph atlas re-rasterizes on its own).
    /// This only happens when a rebuilt window needs another surface
    /// format; an Android suspend keeps the renderer, and its images.
    fn renderer_reset(&mut self, _ctx: &mut Context) {}
    /// Describes the whole interface for this frame. Runs only when something
    /// changed or an animation is running.
    fn update(&mut self, ctx: &mut Context, info: &FrameInfo);
    /// Called when a file is dropped on the window.
    fn file_dropped(&mut self, _ctx: &mut Context, _path: &std::path::Path) {}
    /// Called when the user closes the window. Return `false` to keep the
    /// app running, for example after hiding the window with
    /// [`Context::hide_window`] to keep it in the tray.
    fn close_requested(&mut self, _ctx: &mut Context) -> bool {
        true
    }
    /// Called once with the window, after it is created and before it is
    /// shown. It gives the platform handle for calls rust-glass does not make
    /// itself, through `winit::raw_window_handle::HasWindowHandle`.
    fn window_created(&mut self, _window: &winit::window::Window) {}
}

/// An image for the window and the task bar, in RGBA order with 8 bits per
/// channel.
#[derive(Clone, Debug)]
pub struct WindowIcon {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The pixels, row by row.
    pub rgba: Vec<u8>,
}

/// Settings of the window opened by [`run`].
#[derive(Clone, Debug)]
pub struct Options {
    /// Window title.
    pub title: String,
    /// Initial size in points. The window is made smaller if the screen is.
    pub size: (f32, f32),
    /// Smallest size in points.
    pub min_size: (f32, f32),
    /// Wait for the display refresh before showing a frame.
    pub vsync: bool,
    /// Prefer the integrated GPU on machines with two.
    pub low_power: bool,
    /// Show the window once the first frame is ready. With `false` the app
    /// starts hidden and shows it with [`Context::show_window`].
    pub visible: bool,
    /// Icon of the window and the task bar. Windows and X11 only.
    pub icon: Option<WindowIcon>,
    /// The title bar follows [`Theme::dark`](crate::Theme::dark): a dark
    /// title bar on a dark theme.
    pub title_bar_follows_theme: bool,
    /// Title bar background for the light and the dark theme. Windows 11
    /// only; elsewhere the system draws the title bar.
    pub title_bar_colors: Option<[Color; 2]>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            title: "rust-glass".into(),
            size: (1180.0, 780.0),
            min_size: (480.0, 360.0),
            vsync: true,
            low_power: true,
            visible: true,
            icon: None,
            title_bar_follows_theme: true,
            title_bar_colors: None,
        }
    }
}

/// Events sent to the event loop from other threads.
#[derive(Debug)]
pub(crate) enum HostEvent {
    Access(accesskit_winit::Event),
    Wake,
}

impl From<accesskit_winit::Event> for HostEvent {
    fn from(e: accesskit_winit::Event) -> Self {
        HostEvent::Access(e)
    }
}

/// Writes frames to the file named by `RUST_GLASS_TRACE`.
struct Trace {
    out: std::io::BufWriter<std::fs::File>,
    /// First input since the last frame, and what it was.
    input: Option<(Instant, &'static str)>,
}

impl Trace {
    fn open() -> Option<Self> {
        let path = std::env::var_os("RUST_GLASS_TRACE")?;
        match std::fs::File::create(&path) {
            Ok(f) => Some(Trace { out: std::io::BufWriter::new(f), input: None }),
            Err(e) => {
                log::warn!("cannot write the trace to {}: {e}", path.to_string_lossy());
                None
            }
        }
    }
}

/// Runs one frame of UI code, again when sizes were guessed.
pub(crate) fn run_ui(
    ctx: &mut Context,
    app: &mut dyn App,
    info: &FrameInfo,
    size: crate::geometry::Vec2,
    ppp: f32,
    time: f64,
    events: &[Event],
) {
    ctx.begin_frame(size, ppp, time, events);
    app.update(ctx, info);
    ctx.end_frame();
    let mut tries = 0;
    while ctx.wants_relayout() && tries < 3 {
        tries += 1;
        ctx.begin_frame(size, ppp, time, &[]);
        app.update(ctx, info);
        ctx.end_frame();
    }
    if ctx.wants_relayout() {
        ctx.request_repaint();
    }
}

struct Live {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    cursor: Cursor,
    access: accesskit_winit::Adapter,
    /// Caret rectangle given to the input method, `None` while no field has focus.
    ime: Option<Rect>,
}

/// The GPU device and the renderer, which outlive the window.
///
/// Android tears the window and its surface down when the app is suspended
/// and hands back a fresh one on resume, but the device and the renderer's
/// textures — the glyph atlas, the images apps uploaded — are still valid.
/// Rebuilding them would throw that state away: the atlas cache holds its
/// rasterized glyphs and never re-uploads them into the new renderer, so
/// text would stop drawing, and every `ImageId` would dangle. [`Live`]
/// holds what dies with the window; this holds what survives it.
struct Core {
    gpu: Gpu,
    renderer: Renderer,
    /// The surface format the renderer was built for; a window whose
    /// surface needs another format gets a new renderer.
    format: wgpu::TextureFormat,
}

/// The system clipboard. arboard has no Android backend — the crate does
/// not even compile there — so on Android copying and pasting do nothing.
#[cfg(not(target_os = "android"))]
#[derive(Default)]
struct Clipboard {
    inner: Option<arboard::Clipboard>,
}

#[cfg(not(target_os = "android"))]
impl Clipboard {
    fn copy(&mut self, text: &str) {
        if self.inner.is_none() {
            self.inner = arboard::Clipboard::new().ok();
        }
        if let Some(cb) = &mut self.inner {
            let _ = cb.set_text(text.to_owned());
        }
    }

    fn text(&mut self) -> Option<String> {
        if self.inner.is_none() {
            self.inner = arboard::Clipboard::new().ok();
        }
        self.inner.as_mut().and_then(|cb| cb.get_text().ok())
    }
}

#[cfg(target_os = "android")]
#[derive(Default)]
struct Clipboard;

#[cfg(target_os = "android")]
impl Clipboard {
    fn copy(&mut self, _text: &str) {}

    fn text(&mut self) -> Option<String> {
        None
    }
}

struct Host<A: App> {
    app: A,
    ctx: Context,
    options: Options,
    core: Option<Core>,
    live: Option<Live>,
    proxy: EventLoopProxy<HostEvent>,
    events: Vec<Event>,
    start: Instant,
    last: Instant,
    info: FrameInfo,
    clipboard: Clipboard,
    redraw: bool,
    was_animating: bool,
    error: Option<String>,
    /// When the app asked for a frame with `request_repaint_after`.
    wake_at: Option<Instant>,
    peaks: Peaks,
    trace: Option<Trace>,
    window_dark: Option<bool>,
}

/// Opens a window and runs `app` until the window closes.
///
/// # Errors
///
/// Returns an error when the window or the GPU cannot be set up.
pub fn run(options: Options, app: impl App + 'static) -> Result<(), String> {
    let el = EventLoop::<HostEvent>::with_user_event().build().map_err(|e| e.to_string())?;
    run_with(el, options, app)
}

/// Android entry: runs `app` inside `android_main`.
///
/// On Android the event loop must be built from the
/// [`android_activity::AndroidApp`] the framework passes to `android_main`,
/// so use this there; [`run`] cannot create an event loop on Android.
///
/// # Errors
///
/// Returns an error when the window or the GPU cannot be set up.
#[cfg(target_os = "android")]
pub fn run_android(
    android_app: android_activity::AndroidApp,
    options: Options,
    app: impl App + 'static,
) -> Result<(), String> {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    let mut builder = EventLoop::<HostEvent>::with_user_event();
    builder.with_android_app(android_app);
    let el = builder.build().map_err(|e| e.to_string())?;
    run_with(el, options, app)
}

/// The shared body of [`run`] and [`run_android`].
fn run_with(el: EventLoop<HostEvent>, options: Options, app: impl App + 'static) -> Result<(), String> {
    let start = Instant::now();
    let mut host = Host {
        app,
        ctx: Context::new(),
        options,
        core: None,
        live: None,
        proxy: el.create_proxy(),
        events: Vec::new(),
        start,
        last: Instant::now(),
        info: FrameInfo::default(),
        clipboard: Clipboard::default(),
        redraw: true,
        was_animating: false,
        error: None,
        wake_at: None,
        peaks: Peaks::default(),
        trace: Trace::open(),
        window_dark: None,
    };
    el.run_app(&mut host).map_err(|e| e.to_string())?;
    match host.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

impl<A: App> Host<A> {
    /// Builds the window and its surface. The GPU device and the renderer
    /// from a previous window are kept when the new surface speaks the
    /// format they were built for (the normal case after an Android
    /// suspend). Returns the `Live` window state and whether the renderer
    /// had to be built anew — when it was, its textures are empty.
    fn create(&mut self, el: &ActiveEventLoop) -> Result<(Live, bool), String> {
        let o = &self.options;
        let attrs = Window::default_attributes()
            .with_title(&o.title)
            .with_inner_size(LogicalSize::new(o.size.0, o.size.1))
            .with_min_inner_size(LogicalSize::new(o.min_size.0, o.min_size.1))
            // Shown after the first frame, so there is no flash.
            .with_visible(false);
        let attrs = match &o.icon {
            Some(i) => match winit::window::Icon::from_rgba(i.rgba.clone(), i.width, i.height) {
                Ok(icon) => attrs.with_window_icon(Some(icon)),
                Err(e) => {
                    log::warn!("window icon: {e}");
                    attrs
                }
            },
            None => attrs,
        };
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let proxy = self.proxy.clone();
        self.ctx.set_waker(Waker(Arc::new(move || {
            let _ = proxy.send_event(HostEvent::Wake);
        })));
        // Must exist before the window is shown.
        let access = accesskit_winit::Adapter::with_event_loop_proxy(el, &window, self.proxy.clone());
        // Android has no monitors to fit into; the window is the screen.
        #[cfg(not(target_os = "android"))]
        fit_on_screen(&window);
        let instance = self.core.as_ref().map_or_else(Gpu::instance, |c| c.gpu.instance.clone());
        let surface = instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
        let (gpu, renderer, format, kept) = match self.core.take() {
            Some(core) => {
                let Core { gpu, mut renderer, format: old } = core;
                let format = surface_format(&surface.get_capabilities(&gpu.adapter));
                if format == old {
                    // The device and renderer outlived the window: the
                    // atlas and the images are still there. The surface is
                    // new, so nothing of the last frame carries over.
                    renderer.invalidate();
                    (gpu, renderer, format, true)
                } else {
                    let rebuilt = Renderer::new(&gpu, format);
                    (gpu, rebuilt, format, false)
                }
            }
            None => {
                let gpu = Gpu::new(instance, Some(&surface), o.low_power)?;
                let format = surface_format(&surface.get_capabilities(&gpu.adapter));
                let renderer = Renderer::new(&gpu, format);
                (gpu, renderer, format, false)
            }
        };
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .ok_or("the surface is not supported by the adapter")?;
        config.format = format;
        config.present_mode =
            if o.vsync { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync };
        config.desired_maximum_frame_latency = 1;
        surface.configure(&gpu.device, &config);
        if kept {
            log::info!("window rebuilt; renderer and its textures were kept");
        } else {
            log::info!("rendering on {}", gpu.describe());
        }
        self.core = Some(Core { gpu, renderer, format });
        Ok((Live { window, surface, config, cursor: Cursor::Default, access, ime: None }, !kept))
    }

    fn frame(&mut self) {
        let Some(live) = &mut self.live else { return };
        let Some(core) = &mut self.core else { return };
        let PhysicalSize { width, height } = live.window.inner_size();
        if width == 0 || height == 0 {
            return;
        }
        if (width, height) != (live.config.width, live.config.height) {
            live.config.width = width;
            live.config.height = height;
            live.surface.configure(&core.gpu.device, &live.config);
        }
        let now = Instant::now();
        let mut interval = 0.0;
        if self.was_animating {
            interval = (now - self.last).as_secs_f32() * 1000.0;
            self.info.interval_ms = if self.info.interval_ms == 0.0 {
                interval
            } else {
                self.info.interval_ms * 0.9 + interval * 0.1
            };
        }
        self.last = now;
        self.wake_at = None;

        let stats = core.renderer.poll_stats();
        self.ctx.apply_stats(stats);
        let ppp = live.window.scale_factor() as f32;
        let size = vec2(width as f32, height as f32) / ppp;
        let events = std::mem::take(&mut self.events);
        let time = (now - self.start).as_secs_f64();
        run_ui(&mut self.ctx, &mut self.app, &self.info, size, ppp, time, &events);
        if self.ctx.accessibility() {
            let (ctx, title) = (&self.ctx, &self.options.title);
            live.access.update_if_active(|| ctx.access_update(title));
        }
        if live.ime != self.ctx.ime_area {
            match self.ctx.ime_area {
                Some(r) => {
                    if live.ime.is_none() {
                        live.window.set_ime_allowed(true);
                    }
                    live.window.set_ime_cursor_area(
                        LogicalPosition::new(r.min.x, r.min.y),
                        LogicalSize::new(r.width().max(1.0), r.height().max(1.0)),
                    );
                }
                None => live.window.set_ime_allowed(false),
            }
            live.ime = self.ctx.ime_area;
        }
        let ui_done = Instant::now();
        let smooth = |old: f32, new: f32| if old == 0.0 { new } else { old * 0.9 + new * 0.1 };
        let ui_ms = (ui_done - now).as_secs_f32() * 1000.0;
        self.info.ui_ms = smooth(self.info.ui_ms, ui_ms);

        for u in self.ctx.uploads.drain(..) {
            let id = core.renderer.add_image(u.w, u.h, &u.rgba);
            debug_assert_eq!(id, u.id);
        }
        for id in self.ctx.removed_images.drain(..) {
            core.renderer.remove_image(id);
        }
        core.renderer.upload_atlas(&mut self.ctx.text);

        use wgpu::CurrentSurfaceTexture as C;
        let frame = match live.surface.get_current_texture() {
            C::Success(t) => t,
            C::Suboptimal(t) => {
                // Use it now, reconfigure on the next frame.
                live.config.width = 0;
                t
            }
            C::Outdated | C::Lost => {
                live.surface.configure(&core.gpu.device, &live.config);
                self.redraw = true;
                return;
            }
            _ => {
                self.redraw = !live.window.is_minimized().unwrap_or(false);
                return;
            }
        };
        let enc = Instant::now();
        let view = frame.texture.create_view(&Default::default());
        core.renderer.render(&self.ctx.paint.data, &view, width, height);
        live.window.pre_present_notify();
        core.gpu.queue.present(frame);
        let encode_ms = enc.elapsed().as_secs_f32() * 1000.0;
        self.info.encode_ms = smooth(self.info.encode_ms, encode_ms);
        self.info.gpu = core.renderer.frame_stats;
        let last = FrameTimes { ui_ms, encode_ms, gpu_ms: self.info.gpu.gpu_ms_last, interval_ms: interval };
        self.info.last = last;
        self.info.peak = self.peaks.add(time, last);
        if let Some(t) = &mut self.trace {
            let g = &self.info.gpu;
            let gpu = g.gpu_ms_last.map_or("-".into(), |ms| format!("{ms:.2}"));
            let _ = write!(
                t.out,
                "t={time:.3} frame ui {ui_ms:.2} encode {encode_ms:.2} gpu {gpu} interval {interval:.1} ms, \
                 {} passes, {} kpx redrawn, {} kpx captured",
                g.passes,
                g.redrawn_px / 1000,
                g.captured_px / 1000,
            );
            if let Some((at, what)) = t.input.take() {
                let _ = write!(t.out, ", {what} to present {:.1} ms", at.elapsed().as_secs_f32() * 1000.0);
            }
            let _ = writeln!(t.out);
            let _ = t.out.flush();
        }

        if live.cursor != self.ctx.cursor {
            live.cursor = self.ctx.cursor;
            live.window.set_cursor(match live.cursor {
                Cursor::Default => CursorIcon::Default,
                Cursor::Pointer => CursorIcon::Pointer,
                Cursor::Text => CursorIcon::Text,
                Cursor::Grab => CursorIcon::Default,
                Cursor::ResizeHorizontal => CursorIcon::EwResize,
                Cursor::NotAllowed => CursorIcon::NotAllowed,
            });
        }
        self.was_animating = self.ctx.wants_repaint();
        self.redraw |= self.was_animating;
        self.wake_at =
            self.ctx.repaint_deadline().map(|at| self.start + Duration::from_secs_f64(at.max(0.0)));
        self.sync_window_theme();
    }

    /// A dark title bar on a dark theme, and the title bar colors of the
    /// options.
    fn sync_window_theme(&mut self) {
        let Some(live) = &self.live else { return };
        let dark = self.ctx.theme.dark;
        if !self.options.title_bar_follows_theme || self.window_dark == Some(dark) {
            return;
        }
        self.window_dark = Some(dark);
        live.window.set_theme(Some(if dark { WinitTheme::Dark } else { WinitTheme::Light }));
        #[cfg(target_os = "windows")]
        if let Some(colors) = self.options.title_bar_colors {
            use winit::platform::windows::{Color as WinColor, WindowExtWindows};
            let c = colors[dark as usize].to_array();
            let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let background = WinColor::from_rgb(byte(c[0]), byte(c[1]), byte(c[2]));
            live.window.set_title_background_color(Some(background));
            let text = if dark { WinColor::from_rgb(255, 255, 255) } else { WinColor::from_rgb(0, 0, 0) };
            live.window.set_title_text_color(text);
        }
    }

    fn run_commands(&mut self, el: &ActiveEventLoop) {
        for c in std::mem::take(&mut self.ctx.host_commands) {
            match c {
                HostCommand::Copy(s) => self.clipboard.copy(&s),
                HostCommand::OpenUrl(u) => open_url(&u),
                HostCommand::Close => el.exit(),
                HostCommand::Hide => {
                    if let Some(l) = &self.live {
                        l.window.set_visible(false);
                    }
                }
                HostCommand::Show => {
                    if let Some(l) = &self.live {
                        l.window.set_visible(true);
                        l.window.set_minimized(false);
                        l.window.focus_window();
                        self.redraw = true;
                    }
                }
            }
        }
    }

    fn key(&mut self, k: &WKey) -> Option<Key> {
        Some(match k {
            WKey::Named(n) => match n {
                NamedKey::Enter => Key::Enter,
                NamedKey::Escape => Key::Escape,
                NamedKey::Tab => Key::Tab,
                NamedKey::Space => Key::Space,
                NamedKey::Backspace => Key::Backspace,
                NamedKey::Delete => Key::Delete,
                NamedKey::ArrowLeft => Key::Left,
                NamedKey::ArrowRight => Key::Right,
                NamedKey::ArrowUp => Key::Up,
                NamedKey::ArrowDown => Key::Down,
                NamedKey::Home => Key::Home,
                NamedKey::End => Key::End,
                NamedKey::PageUp => Key::PageUp,
                NamedKey::PageDown => Key::PageDown,
                _ => return None,
            },
            WKey::Character(s) => Key::Char(s.chars().next()?.to_ascii_lowercase()),
            _ => return None,
        })
    }
}

impl<A: App> ApplicationHandler<HostEvent> for Host<A> {
    fn user_event(&mut self, _: &ActiveEventLoop, ev: HostEvent) {
        use accesskit_winit::WindowEvent as W;
        let ev = match ev {
            HostEvent::Access(ev) => ev,
            HostEvent::Wake => {
                self.redraw = true;
                return;
            }
        };
        match ev.window_event {
            W::InitialTreeRequested => self.ctx.set_accessibility(true),
            W::ActionRequested(req) => {
                if let Some((id, a)) = crate::accessibility::from_accesskit(&req) {
                    self.events.push(Event::Access(id, a));
                }
            }
            W::AccessibilityDeactivated => self.ctx.set_accessibility(false),
        }
        self.redraw = true;
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.live.is_some() {
            return;
        }
        match self.create(el) {
            Ok((l, renderer_new)) => {
                if renderer_new {
                    // The renderer was built anew, so its textures are
                    // empty: the glyphs must be rasterized and uploaded
                    // again, and the app's `ImageId`s are dead.
                    self.ctx.text.atlas_lost();
                    self.app.renderer_reset(&mut self.ctx);
                }
                self.app.window_created(&l.window);
                self.live = Some(l);
                self.app.setup(&mut self.ctx);
                self.frame();
                if let Some(l) = &self.live
                    && self.options.visible
                {
                    l.window.set_visible(true);
                }
                self.redraw = true;
                self.run_commands(el);
            }
            Err(e) => {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        // Android drops the window while the app is suspended; `resumed`
        // builds it again. The GPU and renderer are kept, so the glyph
        // atlas and the uploaded images survive the suspend.
        self.live = None;
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        if let Some(l) = &mut self.live {
            l.access.process_event(&l.window, &ev);
        }
        let ppp = self.live.as_ref().map_or(1.0, |l| l.window.scale_factor());
        let mut dirty = true;
        let label = match &ev {
            WindowEvent::MouseInput { state: ElementState::Pressed, .. } => "press",
            WindowEvent::MouseInput { .. } => "release",
            WindowEvent::KeyboardInput { .. } => "key",
            WindowEvent::MouseWheel { .. } => "scroll",
            WindowEvent::CursorMoved { .. } => "move",
            _ => "input",
        };
        match ev {
            WindowEvent::CloseRequested => {
                if self.app.close_requested(&mut self.ctx) {
                    el.exit();
                    return;
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw = false;
                self.frame();
                dirty = false;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(ppp);
                self.events.push(Event::PointerMoved(vec2(p.x, p.y)));
            }
            WindowEvent::CursorLeft { .. } => self.events.push(Event::PointerLeft),
            WindowEvent::MouseInput { state, button, .. } => match (state, button) {
                (ElementState::Pressed, MouseButton::Left) => self.events.push(Event::PointerDown),
                (ElementState::Released, MouseButton::Left) => self.events.push(Event::PointerUp),
                (ElementState::Pressed, MouseButton::Right) => self.events.push(Event::SecondaryDown),
                _ => dirty = false,
            },
            WindowEvent::Touch(t) => {
                // Every touch, for logcat: the Android smoke test (and bug
                // reports from real devices) can then see which phases
                // arrived and where.
                log::info!("touch {:?} at {:.0},{:.0}", t.phase, t.location.x, t.location.y);
                self.events.extend(touch_events(&t, ppp));
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let d = match delta {
                    MouseScrollDelta::LineDelta(x, y) => vec2(x, y) * 56.0,
                    MouseScrollDelta::PixelDelta(p) => {
                        let p = p.to_logical::<f32>(ppp);
                        vec2(p.x, p.y)
                    }
                };
                self.events.push(Event::Scroll(d));
            }
            WindowEvent::ModifiersChanged(m) => {
                let s = m.state();
                self.events.push(Event::Modifiers(Modifiers {
                    shift: s.shift_key(),
                    ctrl: s.control_key(),
                    alt: s.alt_key(),
                    command: if cfg!(target_os = "macos") { s.super_key() } else { s.control_key() },
                }));
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let m = self.ctx.input.modifiers;
                if let Some(k) = self.key(&event.logical_key) {
                    if k == Key::Char('v') && m.command {
                        if let Some(t) = self.clipboard.text() {
                            self.events.push(Event::Paste(t));
                        }
                    } else {
                        self.events.push(Event::Key(k));
                    }
                }
                if !m.command
                    && let Some(t) = &event.text
                    && !t.chars().all(char::is_control)
                {
                    self.events.push(Event::Text(t.to_string()));
                }
            }
            WindowEvent::Ime(Ime::Commit(t)) => {
                self.events.push(Event::Preedit(String::new(), None));
                self.events.push(Event::Text(t));
            }
            WindowEvent::Ime(Ime::Preedit(t, c)) => self.events.push(Event::Preedit(t, c)),
            WindowEvent::Ime(Ime::Disabled) => self.events.push(Event::Preedit(String::new(), None)),
            WindowEvent::Focused(f) => self.events.push(Event::Focus(f)),
            WindowEvent::DroppedFile(p) => self.app.file_dropped(&mut self.ctx, &p),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {}
            WindowEvent::Occluded(false) | WindowEvent::ThemeChanged(_) => {}
            _ => dirty = false,
        }
        self.redraw |= dirty;
        if dirty
            && let Some(t) = &mut self.trace
            && t.input.is_none()
        {
            t.input = Some((Instant::now(), label));
        }
        self.run_commands(el);
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.run_commands(el);
        let Some(live) = &mut self.live else { return };
        let Some(core) = &mut self.core else { return };
        let now = Instant::now();
        if self.wake_at.is_some_and(|at| at <= now) {
            self.wake_at = None;
            self.redraw = true;
        }
        if self.redraw {
            live.window.request_redraw();
            el.set_control_flow(ControlFlow::Wait);
            return;
        }
        // Nothing to draw, but measurements may still be on their way.
        let mut until = self.wake_at;
        if core.renderer.stats_pending() {
            let stats = core.renderer.poll_stats();
            if self.ctx.apply_stats(stats) {
                live.window.request_redraw();
            }
            let soon = now + Duration::from_millis(8);
            until = Some(until.map_or(soon, |at| at.min(soon)));
        }
        el.set_control_flow(match until {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        });
    }
}

/// The 8-bit format the renderer prefers for the surfaces of `caps`.
fn surface_format(caps: &wgpu::SurfaceCapabilities) -> wgpu::TextureFormat {
    caps.formats
        .iter()
        .copied()
        .find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm))
        .unwrap_or(caps.formats[0])
}

/// The input events a touch turns into.
///
/// A touch that ends is a click: the pointer stays where the finger was,
/// so the widget that was pressed still has hover when the release lands
/// on it this frame — hover is what turns a release into a click, and a
/// mouse leaves where a finger does not. Sending `PointerLeft` here (the
/// way a mouse leaving does) made every tap land on no widget at all.
///
/// A touch the system cancels must not click: it ends as the pointer
/// leaving, which drops the hover highlight too.
///
/// Every touch also reports itself as a `Finger` event, so canvases that
/// need more than the first finger (pinch zoom, two-finger pans) can see
/// them all through [`Input::fingers`](crate::Input::fingers).
fn touch_events(t: &winit::event::Touch, ppp: f64) -> Vec<Event> {
    let p = t.location.to_logical::<f32>(ppp);
    let pos = vec2(p.x, p.y);
    let mut events = vec![Event::PointerMoved(pos)];
    let force = t
        .force
        .map(|f| match f {
            winit::event::Force::Calibrated { force, .. } => force,
            winit::event::Force::Normalized(n) => n,
        })
        .map(|n| n as f32);
    let finger = |phase| Event::Finger { id: t.id, phase, pos, force };
    match t.phase {
        winit::event::TouchPhase::Started => {
            events.push(Event::PointerDown);
            events.push(finger(FingerPhase::Down));
        }
        winit::event::TouchPhase::Moved => events.push(finger(FingerPhase::Move)),
        winit::event::TouchPhase::Ended => {
            events.push(Event::PointerUp);
            events.push(finger(FingerPhase::Up));
        }
        winit::event::TouchPhase::Cancelled => {
            events.push(Event::PointerUp);
            events.push(Event::PointerLeft);
            events.push(finger(FingerPhase::Cancel));
        }
    }
    events
}

/// Center the window on its monitor, smaller if it would not fit.
#[cfg(not(target_os = "android"))]
fn fit_on_screen(window: &Window) {
    let Some(m) = window.current_monitor().or_else(|| window.primary_monitor()) else { return };
    let (area, at) = (m.size(), m.position());
    // Room for a taskbar or dock and the title bar.
    let reserve = (96.0 * m.scale_factor()) as u32;
    let size = window.inner_size();
    let w = size.width.min(area.width.saturating_sub(reserve / 4));
    let h = size.height.min(area.height.saturating_sub(reserve));
    if (w, h) != (size.width, size.height) {
        let _ = window.request_inner_size(PhysicalSize::new(w, h));
    }
    let x = at.x + (area.width.saturating_sub(w) / 2) as i32;
    let y = at.y + (area.height.saturating_sub(h + reserve / 2) / 3) as i32;
    window.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
}

fn open_url(u: &str) {
    if !(u.starts_with("https://") || u.starts_with("http://")) {
        return;
    }
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("explorer").arg(u).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(u).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(u).spawn();
    if let Err(e) = r {
        log::warn!("could not open {u}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(phase: winit::event::TouchPhase, at: (f64, f64)) -> winit::event::Touch {
        winit::event::Touch {
            device_id: winit::event::DeviceId::dummy(),
            phase,
            location: at.into(),
            force: None,
            id: 0,
        }
    }

    /// The regression of the dead Android buttons: a tap's release used to
    /// carry `PointerLeft`, which cleared the pointer, and with it hover,
    /// so `interact` never saw a click. The release of a touch that ended
    /// must leave the pointer in place. (The trailing `Finger` event rides
    /// along for the multi-touch canvases; the pointer tests ignore it.)
    #[test]
    fn a_touch_that_ends_does_not_take_the_pointer_with_it() {
        let down = touch_events(&touch(winit::event::TouchPhase::Started, (80.0, 40.0)), 2.0);
        assert!(matches!(&down[..], [Event::PointerMoved(_), Event::PointerDown, Event::Finger { .. }]));
        let up = touch_events(&touch(winit::event::TouchPhase::Ended, (80.0, 40.0)), 2.0);
        // The release lands where the finger was, in points, and the
        // pointer is not taken away with it.
        assert!(matches!(
            &up[..],
            [Event::PointerMoved(p), Event::PointerUp, Event::Finger { .. }] if *p == vec2(40.0, 20.0)
        ));
    }

    /// The system cancelling a touch (a call, a palm) ends the press
    /// without a click: the pointer goes with it, so no widget stays
    /// hovered either.
    #[test]
    fn a_cancelled_touch_ends_as_the_pointer_leaving() {
        let up = touch_events(&touch(winit::event::TouchPhase::Cancelled, (80.0, 40.0)), 2.0);
        assert!(matches!(&up[..], [_, Event::PointerUp, Event::PointerLeft, Event::Finger { .. }]));
    }
}

#[cfg(test)]
mod finger_tests {
    use super::*;
    use crate::input::{Event, FingerPhase};

    fn touch(phase: winit::event::TouchPhase, id: u64, at: (f64, f64)) -> winit::event::Touch {
        winit::event::Touch {
            device_id: winit::event::DeviceId::dummy(),
            phase,
            location: at.into(),
            force: None,
            id,
        }
    }

    /// The pointer stream and the finger stream report the same touch: the
    /// first finger drives the pointer (buttons, clicks), and every finger
    /// reports itself so pinch-zoom canvases can see them all.
    #[test]
    fn a_touch_feeds_the_pointer_and_the_fingers() {
        let down = touch_events(&touch(winit::event::TouchPhase::Started, 3, (80.0, 40.0)), 2.0);
        assert!(matches!(
            &down[..],
            [_, Event::PointerDown, Event::Finger { id: 3, phase: FingerPhase::Down, .. }]
        ));
        let up = touch_events(&touch(winit::event::TouchPhase::Ended, 3, (80.0, 40.0)), 2.0);
        assert!(matches!(
            &up[..],
            [_, Event::PointerUp, Event::Finger { id: 3, phase: FingerPhase::Up, .. }]
        ));
        // A second finger moves: pointer follows it, and the finger stream
        // says which one moved.
        let moved = touch_events(&touch(winit::event::TouchPhase::Moved, 7, (10.0, 10.0)), 2.0);
        assert!(matches!(
            &moved[..],
            [Event::PointerMoved(_), Event::Finger { id: 7, phase: FingerPhase::Move, .. }]
        ));
    }

    /// A cancelled touch ends the pointer without a click, and the finger
    /// stream carries the cancel so gestures can abort their strokes.
    #[test]
    fn a_cancelled_touch_reports_itself_as_cancelled() {
        let cancelled = touch_events(&touch(winit::event::TouchPhase::Cancelled, 1, (5.0, 5.0)), 1.0);
        assert!(matches!(
            &cancelled[..],
            [_, Event::PointerUp, Event::PointerLeft, Event::Finger { phase: FingerPhase::Cancel, .. }]
        ));
    }
}
