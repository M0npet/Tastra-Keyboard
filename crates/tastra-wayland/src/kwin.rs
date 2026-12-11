// SPDX-License-Identifier: GPL-3.0-or-later

//! The keyboard as KWin's virtual keyboard.
//!
//! KWin starts the program named in the virtual-keyboard settings and offers
//! only that program `zwp_input_method_v1` (text goes out through it) and
//! `zwp_input_panel_v1` (the surface becomes the keyboard panel).
//!
//! The slide: KWin takes the bounding box of the surface's input region as the
//! panel's geometry and resizes the focused application to it at once. So the
//! surface always has the panel's full height, the picture moves up inside
//! it, and the input region grows with the picture; the application is pushed
//! up in step. The region is never empty: empty means "the whole surface".

use std::error::Error;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use tastra_core::board::{Board, Dirty, Op};
use tastra_core::geometry::Metrics;
use tastra_core::lexicon::{import_qt_learning, Paths};
use tastra_core::reveal::{plasma_duration_ms, Reveal};
use tastra_core::settings::{Settings, Store};
use tastra_core::visibility::Visibility;
use tastra_render::{system_prefers_light, Canvas, EmojiFont, Font, Palette, PixelRect, Renderer};
use wayland_client::backend::WaylandError;
use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::WlCompositor,
    wl_output::{self, WlOutput},
    wl_pointer::{self, WlPointer},
    wl_region::WlRegion,
    wl_registry::{self, WlRegistry},
    wl_seat::{self, WlSeat},
    wl_shm::WlShm,
    wl_shm_pool::WlShmPool,
    wl_surface::WlSurface,
    wl_touch::{self, WlTouch},
};
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
};
use wayland_protocols::wp::input_method::zv1::client::{
    zwp_input_method_context_v1::{self, ZwpInputMethodContextV1},
    zwp_input_method_v1::{self, ZwpInputMethodV1},
    zwp_input_panel_surface_v1::{Position, ZwpInputPanelSurfaceV1},
    zwp_input_panel_v1::ZwpInputPanelV1,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};

use crate::datacontrol::DataControl;
use crate::fakeinput::{protocol::org_kde_kwin_fake_input::OrgKdeKwinFakeInput, FakeInput};
use crate::shm::{BufferId, Pool};
use tastra_core::clipboard::Request;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1;

/// Without a frame callback for this long (the compositor does not show the
/// panel right now), the slide moves on by the clock.
const FRAME_WATCHDOG_MS: u64 = 50;
/// Left mouse button (linux/input-event-codes.h).
const BTN_LEFT: u32 = 0x110;

/// Runs the keyboard until the compositor closes the connection.
pub fn run(conn: Connection) -> Result<(), Box<dyn Error>> {
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());

    let mut app = App::new(qh);
    queue.roundtrip(&mut app)?; // the globals
    queue.roundtrip(&mut app)?; // the screen's size and scale
    app.check_globals()?;
    app.start_clipboard();

    loop {
        if TERMINATED.load(Ordering::Relaxed) {
            // Logout or the keyboard being switched: what was learned since
            // the last save goes to disk first.
            app.board.engine.save_learning();
            return Ok(());
        }
        app.update();
        not_ready_is_fine(queue.flush())?;
        if let Some(guard) = queue.prepare_read() {
            // The Wayland socket and the clipboard's pipes.
            let mut fds = vec![libc::pollfd { fd: guard.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 }];
            fds.extend(app.clipboard.as_ref().map(DataControl::poll_fds).unwrap_or_default());
            // SAFETY: valid pollfds; the fds are open while `guard` and the
            // clipboard's pipes live.
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, app.timeout_ms()) };
            if ready > 0 && fds[0].revents != 0 {
                not_ready_is_fine(guard.read().map(drop))?;
            }
        }
        queue.dispatch_pending(&mut app)?;
        app.exchange_clipboard();
    }
}

static TERMINATED: AtomicBool = AtomicBool::new(false);

extern "C" fn terminated(_signal: libc::c_int) {
    TERMINATED.store(true, Ordering::Relaxed);
}

/// SIGTERM, SIGINT and SIGHUP end the loop instead of the process (without
/// SA_RESTART, so that `poll` returns).
pub fn watch_for_termination() {
    // SAFETY: the handler only stores into an atomic, which is
    // async-signal-safe; the zeroed sigaction has an empty mask and no flags.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = terminated as extern "C" fn(libc::c_int) as libc::sighandler_t;
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// A socket that is not ready (a message has arrived in part, or the
/// compositor is slow to read) is no error: the loop comes round again.
fn not_ready_is_fine(result: Result<(), WaylandError>) -> Result<(), WaylandError> {
    match result {
        Err(WaylandError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
        other => other,
    }
}

/// The mouse among the fingers (touch ids are not negative).
const MOUSE: i32 = -1;

/// The panel while it is on screen.
struct Panel {
    surface: WlSurface,
    _role: ZwpInputPanelSurfaceV1,
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    /// A frame callback is out since this time.
    frame: Option<(WlCallback, u64)>,
    /// The offset of the picture in the frame on screen.
    offset: Option<u32>,
    /// Canvas pixels changed since that frame.
    damage: Option<PixelRect>,
    /// The surface size last sent, in logical pixels.
    size: (u32, u32),
}

#[derive(Default)]
struct Screen {
    output: Option<WlOutput>,
    xdg: Option<ZxdgOutputV1>,
    /// Current mode in device pixels, as the panel is mounted.
    mode: (i32, i32),
    /// Turned by 90° or 270°.
    sideways: bool,
    integer_scale: i32,
    /// Size in logical pixels (xdg-output).
    logical: Option<(i32, i32)>,
}

pub(crate) struct App {
    qh: QueueHandle<App>,
    started: Instant,

    compositor: Option<WlCompositor>,
    shm: Option<WlShm>,
    seat: Option<WlSeat>,
    xdg_outputs: Option<ZxdgOutputManagerV1>,
    viewporter: Option<WpViewporter>,
    fractional_scales: Option<WpFractionalScaleManagerV1>,
    input_method: Option<ZwpInputMethodV1>,
    input_panel: Option<ZwpInputPanelV1>,
    data_control: Option<ExtDataControlManagerV1>,
    /// The desktop clipboard, if the compositor offers ext-data-control.
    clipboard: Option<DataControl>,
    /// Shortcuts for the text-editing panel, if the compositor is KWin.
    fake_input: Option<FakeInput>,
    /// Key sounds, if PulseAudio's library (or PipeWire's) is there.
    sound: Option<crate::sound::Player>,
    screen: Screen,

    touch: Option<WlTouch>,
    pointer: Option<WlPointer>,
    pointer_at: (f64, f64),
    context: Option<ZwpInputMethodContextV1>,
    /// From `commit_state`; goes back with everything sent.
    serial: u32,
    /// KWin has the text of a preedit to commit by itself.
    kwin_holds_preedit: bool,

    board: Board,
    renderer: Renderer,
    visibility: Visibility,
    reveal: Reveal,
    /// Where the settings are kept.
    store: Store,
    /// A whole slide at Plasma's animation speed.
    slide_ms: u32,
    /// Plasma's colours are light (for the "system" theme).
    system_light: bool,

    /// The scale the compositor asked for, in 120ths; 0: not told yet.
    preferred_scale: u32,
    /// The scale the picture is drawn at, in 120ths.
    scale: u32,
    canvas: Option<Canvas>,
    pool: Option<Pool>,
    pools_made: u32,
    panel: Option<Panel>,
    /// The picture, its place or the screen changed: a new frame is due.
    needs_frame: bool,
    needs_layout: bool,
}

impl App {
    fn new(qh: QueueHandle<App>) -> App {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| std::path::Path::new(&home).join(".config")));
        let kdeglobals = config.and_then(|dir| std::fs::read_to_string(dir.join("kdeglobals")).ok()).unwrap_or_default();
        let font = Font::system();
        if font.is_none() {
            eprintln!("tastra: no font found (set TASTRA_FONT to a .ttf file); keys have no letters");
        }
        let paths = Paths::system();
        let store = Store::system();
        let settings = first_settings(&store, &paths);
        let mut board = Board::new(paths);
        board.can_play_sound = crate::sound::Player::available();
        board.apply_settings(settings);
        let slide_ms = plasma_duration_ms(&kdeglobals);
        let system_light = system_prefers_light(&kdeglobals);
        let mut renderer = Renderer::new(font).with_emoji(EmojiFont::system());
        renderer.set_palette(Palette::from_settings(board.settings(), system_light));
        let reveal = Reveal::new(if board.settings().panel_slide { slide_ms } else { 0 });
        App {
            qh,
            started: Instant::now(),
            compositor: None,
            shm: None,
            seat: None,
            xdg_outputs: None,
            viewporter: None,
            fractional_scales: None,
            input_method: None,
            input_panel: None,
            data_control: None,
            clipboard: None,
            fake_input: None,
            sound: None,
            screen: Screen { integer_scale: 1, ..Screen::default() },
            touch: None,
            pointer: None,
            pointer_at: (0.0, 0.0),
            context: None,
            serial: 0,
            kwin_holds_preedit: false,
            board,
            renderer,
            visibility: Visibility::default(),
            reveal,
            store,
            slide_ms,
            system_light,
            preferred_scale: 0,
            scale: 120,
            canvas: None,
            pool: None,
            pools_made: 0,
            panel: None,
            needs_frame: false,
            needs_layout: true,
        }
    }

    fn check_globals(&self) -> Result<(), Box<dyn Error>> {
        if self.input_method.is_none() || self.input_panel.is_none() {
            return Err("the compositor does not offer zwp_input_method_v1 and zwp_input_panel_v1 to this program. \
                KWin gives them only to the keyboard chosen in System Settings > Keyboard > Virtual Keyboard."
                .into());
        }
        if self.compositor.is_none() || self.shm.is_none() || self.screen.output.is_none() {
            return Err("the compositor lacks wl_compositor (version 4), wl_shm or a wl_output".into());
        }
        Ok(())
    }

    pub(crate) fn clipboard_mut(&mut self) -> Option<&mut DataControl> {
        self.clipboard.as_mut()
    }

    /// The clipboard, once the globals are known.
    fn start_clipboard(&mut self) {
        if let (Some(manager), Some(seat)) = (&self.data_control, &self.seat) {
            self.clipboard = Some(DataControl::new(manager.clone(), seat, &self.qh));
        } else {
            eprintln!("tastra: no ext-data-control: no clipboard");
        }
    }

    /// What the clipboard and the keyboard have for each other.
    fn exchange_clipboard(&mut self) {
        let now = self.now();
        let Some(clipboard) = &mut self.clipboard else { return };
        clipboard.service(now);
        if let Some(content) = clipboard.take_changed() {
            self.board.clipboard_changed(content, now);
        }
        Self::send_clipboard_requests(&mut self.board, clipboard, &self.qh);
    }

    /// The keyboard's copies, before the Ctrl+V that pastes them.
    fn send_clipboard_requests(board: &mut Board, clipboard: &mut DataControl, qh: &QueueHandle<App>) {
        for request in board.take_clipboard_requests() {
            match request {
                Request::SetText(text) => clipboard.set_text(&text, qh),
                Request::SetImage(data, mime) => clipboard.set_image(data, &mime, qh),
            }
        }
    }

    pub(crate) fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// Whether fractional scales can be used: the buffer is then drawn at
    /// the exact scale and the viewport gives the surface its logical size.
    fn fractional(&self) -> bool {
        self.viewporter.is_some() && self.fractional_scales.is_some()
    }

    /// The screen's size in logical pixels.
    fn screen_size(&self) -> (u32, u32) {
        let screen = &self.screen;
        let (w, h) = screen.logical.unwrap_or_else(|| {
            let (w, h) = if screen.sideways { (screen.mode.1, screen.mode.0) } else { screen.mode };
            (w / screen.integer_scale.max(1), h / screen.integer_scale.max(1))
        });
        (w.max(1) as u32, h.max(1) as u32)
    }

    /// The scale to draw at, in 120ths.
    fn wanted_scale(&self) -> u32 {
        if !self.fractional() {
            return self.screen.integer_scale.max(1) as u32 * 120;
        }
        if self.preferred_scale > 0 {
            return self.preferred_scale;
        }
        // Not told yet: what the screen's two sizes say, to the nearest 120th.
        let device = if self.screen.sideways { self.screen.mode.1 } else { self.screen.mode.0 };
        match self.screen.logical {
            Some((logical, _)) if logical > 0 && device > 0 => (device as f32 * 120.0 / logical as f32).round().max(1.0) as u32,
            _ => 120,
        }
    }

    /// Places the keys for the screen; a new size or scale means a new picture.
    fn lay_out(&mut self) {
        self.needs_layout = false;
        let (width, height) = self.screen_size();
        let scale = self.wanted_scale();
        self.board.resize(width, Metrics::for_screen(width, height));
        let Some(placement) = self.board.placement() else { return };
        let pixels = |logical: u32| ((logical as u64 * scale as u64 + 60) / 120) as u32;
        let (w, h) = (pixels(placement.width), pixels(placement.height));
        let same_size = self.canvas.as_ref().is_some_and(|c| (c.width, c.height) == (w, h));
        if !same_size {
            self.canvas = Some(Canvas::new(w, h));
            self.pool = None;
        }
        if !same_size || self.scale != scale {
            self.scale = scale;
            self.board.take_dirty();
            self.board.take_chips_dirty();
            self.draw_all();
        }
        self.sync();
    }

    /// Sends what the board typed and draws what it changed.
    fn sync(&mut self) {
        if let Some(clipboard) = &mut self.clipboard {
            Self::send_clipboard_requests(&mut self.board, clipboard, &self.qh);
        }
        for op in self.board.take_outputs() {
            let Some(context) = &self.context else { continue };
            match op {
                Op::Commit(text) => {
                    context.commit_string(self.serial, text);
                    // KWin (inputmethod.cpp) keeps the commit argument of the
                    // last preedit_string and commits it itself when the user
                    // touches the text window, presses a hardware key or
                    // focus moves; a commit_string does not clear it. Without
                    // this, "hello" + "." and a tap in the text typed "hello"
                    // a second time.
                    if std::mem::take(&mut self.kwin_holds_preedit) {
                        context.preedit_cursor(0);
                        context.preedit_string(self.serial, String::new(), String::new());
                    }
                }
                Op::Preedit(text) => {
                    // KWin applies the cursor (bytes) on the next
                    // preedit_string.
                    context.preedit_cursor(text.len() as i32);
                    self.kwin_holds_preedit = !text.is_empty();
                    context.preedit_string(self.serial, text.clone(), text);
                }
                // KWin maps (index, length) to text-input-v3 (before, after)
                // as before = -index, after = index + length; the client
                // applies it together with the commit_string that follows.
                Op::Delete { before, after } => context.delete_surrounding_text(-(before as i32), (before + after) as u32),
                Op::Chord(chord) => {
                    if let Some(fake_input) = &self.fake_input {
                        fake_input.send(chord);
                    }
                }
                Op::Key(key) => {
                    let sym = key.keysym();
                    let time = self.now() as u32;
                    context.keysym(self.serial, time, sym, 1, 0);
                    context.keysym(self.serial, time, sym, 0, 0);
                }
            }
        }
        if self.board.take_settings_changed() {
            self.settings_changed();
        }
        for name in self.board.take_sounds() {
            let volume = self.board.settings().key_sound_volume;
            self.sound.get_or_insert_with(crate::sound::Player::new).play(name, volume);
        }
        let areas = self.board.take_areas();
        let strip = self.board.take_chips_dirty();
        let keys = match self.board.take_dirty() {
            Dirty::All => return self.draw_all(),
            Dirty::Resize => {
                // Another key size: another panel height.
                self.needs_layout = true;
                return self.lay_out();
            }
            Dirty::Keys(keys) => {
                // Where a key preview was first: the keys drawn next go over it.
                for area in &areas {
                    let Some(canvas) = &mut self.canvas else { break };
                    if let Some(rect) = self.renderer.draw_area(canvas, &self.board, *area, self.scale as f32 / 120.0) {
                        self.changed(rect);
                    }
                }
                keys.into_iter().for_each(|key| self.draw_key(key));
                true
            }
            Dirty::Nothing => false,
        };
        // The choices of a held key lie over the strip; everything is drawn
        // again when they close.
        if strip && self.board.popup().is_none() {
            self.draw_strip();
        }
        // The pressed key's preview lies over keys and the strip drawn again.
        if keys || strip {
            if let Some(canvas) = &mut self.canvas {
                if let Some(rect) = self.renderer.draw_preview(canvas, &self.board, self.scale as f32 / 120.0) {
                    self.changed(rect);
                }
            }
        }
        let trail = self.board.take_trail();
        if !trail.is_empty() {
            let Some(canvas) = &mut self.canvas else { return };
            if let Some(rect) = self.renderer.draw_trail(canvas, &trail, self.scale as f32 / 120.0) {
                self.changed(rect);
            }
        }
    }

    /// The user changed a setting on the keyboard: kept, and the colours
    /// and the slide follow it.
    fn settings_changed(&mut self) {
        let settings = self.board.settings();
        if let Err(error) = self.store.save(settings) {
            eprintln!("tastra: settings not saved to {}: {error}", self.store.file.display());
        }
        self.reveal.set_duration(if settings.panel_slide { self.slide_ms } else { 0 });
        let palette = Palette::from_settings(settings, self.system_light);
        if &palette != self.renderer.palette() {
            self.renderer.set_palette(palette);
            self.draw_all();
        }
    }

    fn draw_strip(&mut self) {
        let Some(canvas) = &mut self.canvas else { return };
        let Some(rect) = self.renderer.draw_strip(canvas, &self.board, self.scale as f32 / 120.0) else { return };
        self.changed(rect);
    }

    /// A part of the picture was drawn again.
    fn changed(&mut self, rect: tastra_render::PixelRect) {
        if let Some(pool) = &mut self.pool {
            pool.mark_stale(rect);
        }
        if let Some(panel) = &mut self.panel {
            panel.damage = Some(panel.damage.map_or(rect, |old| old.union(rect)));
        }
        self.needs_frame = true;
    }

    fn draw_all(&mut self) {
        let Some(canvas) = &mut self.canvas else { return };
        self.renderer.draw(canvas, &self.board, self.scale as f32 / 120.0);
        if let Some(pool) = &mut self.pool {
            pool.invalidate();
        }
        if let Some(panel) = &mut self.panel {
            panel.offset = None;
        }
        self.needs_frame = true;
    }

    fn draw_key(&mut self, key: usize) {
        let Some(canvas) = &mut self.canvas else { return };
        let Some(rect) = self.renderer.draw_key(canvas, &self.board, key, self.scale as f32 / 120.0) else { return };
        self.changed(rect);
    }

    /// Brings the panel in line with the state: called before every wait.
    fn update(&mut self) {
        let now = self.now();
        let wanted = self.visibility.visible(now);
        if wanted {
            if self.panel.is_none() {
                self.map_panel();
            }
            self.reveal.show(now);
        } else {
            self.reveal.hide(now);
        }
        if self.panel.is_none() {
            return;
        }
        if self.needs_layout {
            self.lay_out();
        }
        // Held keys: Backspace repeats, long-press choices open.
        self.board.tick(now);
        self.sync();

        let waiting = self.panel.as_ref().and_then(|panel| panel.frame.as_ref()).is_some_and(|(_, since)| now < since + FRAME_WATCHDOG_MS);
        if (self.reveal.animating() || self.needs_frame) && !waiting {
            self.reveal.tick(now);
            if let Some(placement) = self.board.placement() {
                self.reveal.settle(placement.height);
            }
            if !wanted && self.reveal.value() == 0.0 {
                self.unmap_panel();
            } else {
                self.present(now);
            }
        } else if !wanted && !self.reveal.animating() && self.reveal.value() == 0.0 {
            self.unmap_panel();
        }
    }

    /// How long the event loop may sleep; -1: until the compositor speaks.
    fn timeout_ms(&self) -> i32 {
        let now = self.now();
        let mut wake: Option<u64> = self.visibility.deadline_ms();
        if let Some(at) = self.clipboard.as_ref().and_then(DataControl::deadline) {
            wake = Some(wake.map_or(at, |old| old.min(at)));
        }
        if let Some(panel) = &self.panel {
            if let Some(at) = self.board.deadline() {
                wake = Some(wake.map_or(at, |old| old.min(at)));
            }
            if self.reveal.animating() {
                // No callback out and still sliding: no buffer was free. Its
                // release wakes us; the watchdog is only the safety net.
                let frame = panel.frame.as_ref().map_or(now, |(_, since)| *since) + FRAME_WATCHDOG_MS;
                wake = Some(wake.map_or(frame, |at| at.min(frame)));
            }
        }
        wake.map_or(-1, |at| at.saturating_sub(now).min(i32::MAX as u64) as i32)
    }

    fn map_panel(&mut self) {
        let (Some(compositor), Some(input_panel), Some(output)) = (&self.compositor, &self.input_panel, &self.screen.output) else {
            return;
        };
        let surface = compositor.create_surface(&self.qh, ());
        let role = input_panel.get_input_panel_surface(&surface, &self.qh, ());
        role.set_toplevel(output, Position::CenterBottom as u32);
        let (viewport, fractional) = match (&self.viewporter, &self.fractional_scales) {
            (Some(viewporter), Some(scales)) => {
                (Some(viewporter.get_viewport(&surface, &self.qh, ())), Some(scales.get_fractional_scale(&surface, &self.qh, ())))
            }
            _ => (None, None),
        };
        self.panel = Some(Panel { surface, _role: role, viewport, fractional, frame: None, offset: None, damage: None, size: (0, 0) });
        self.needs_layout = true;
        self.needs_frame = true;
    }

    fn unmap_panel(&mut self) {
        let Some(panel) = self.panel.take() else { return };
        if let Some(viewport) = panel.viewport {
            viewport.destroy();
        }
        if let Some(fractional) = panel.fractional {
            fractional.destroy();
        }
        // The role has no destroy request; it goes with its surface.
        panel.surface.destroy();
        // With the surface gone the compositor reads no buffer of ours, and
        // not every compositor says so with a release event.
        if let Some(pool) = &mut self.pool {
            for slot in &mut pool.slots {
                slot.busy = false;
            }
        }
        self.board.cancel();
        self.sync();
        self.needs_frame = false;
        // The picture and the buffers stay: the next slide in starts at once.
    }

    /// Sends a frame: the top rows of the canvas, as far as the slide has come.
    fn present(&mut self, now: u64) {
        let (Some(panel), Some(canvas), Some(placement), Some(compositor), Some(shm)) =
            (&mut self.panel, &self.canvas, self.board.placement(), &self.compositor, &self.shm)
        else {
            return;
        };
        if self.pool.is_none() {
            self.pools_made += 1;
            match Pool::new(shm, &self.qh, self.pools_made, canvas.width, canvas.height) {
                Ok(pool) => self.pool = Some(pool),
                Err(error) => {
                    eprintln!("tastra: no memory for the picture: {error}");
                    return;
                }
            }
        }
        let (width, height) = (placement.width, placement.height);
        let shown = self.reveal.shown_height(height);
        let offset = (((height - shown) as u64 * self.scale as u64 + 60) / 120).min(canvas.height as u64 - 1) as u32;
        if panel.offset == Some(offset) && panel.damage.is_none() {
            // The slide has not come a pixel further: only ask for the next frame.
            panel.frame = self.reveal.animating().then(|| (panel.surface.frame(&self.qh, ()), now));
            if panel.frame.is_some() {
                panel.surface.commit();
            }
            self.needs_frame = false;
            return;
        }

        let Some(pool) = &mut self.pool else { return };
        // Both buffers with the compositor: the release event brings us back.
        let Some(index) = pool.free_slot() else { return };

        let stride = canvas.width as usize * 4;
        let rows = (canvas.height - offset) as usize;

        let whole = PixelRect { x: 0, y: 0, w: canvas.width, h: canvas.height };
        let slot_offset = pool.slots[index].offset;
        let stale = pool.slots[index].stale.take();
        let pixels = pool.pixels(index);
        if slot_offset != Some(offset) {
            pixels[..offset as usize * stride].fill(0);
            pixels[offset as usize * stride..].copy_from_slice(&canvas.data[..rows * stride]);
        } else if let Some(rect) = stale {
            let (from, to) = (rect.x as usize * 4, (rect.x + rect.w) as usize * 4);
            for y in rect.y as usize..((rect.y + rect.h) as usize).min(rows) {
                let (source, target) = (y * stride, (y + offset as usize) * stride);
                pixels[target + from..target + to].copy_from_slice(&canvas.data[source + from..source + to]);
            }
        }
        let slot = &mut pool.slots[index];
        slot.offset = Some(offset);
        slot.busy = true;

        let surface = &panel.surface;
        if panel.size != (width, height) {
            panel.size = (width, height);
            match &panel.viewport {
                Some(viewport) => viewport.set_destination(width as i32, height as i32),
                None => surface.set_buffer_scale((self.scale / 120) as i32),
            }
        }
        surface.attach(Some(&slot.buffer), 0, 0);
        let damage = if panel.offset == Some(offset) { panel.damage } else { Some(whole) };
        if let Some(rect) = damage {
            surface.damage_buffer(rect.x as i32, (rect.y + offset) as i32, rect.w as i32, rect.h as i32);
        }
        panel.offset = Some(offset);
        panel.damage = None;

        let region = compositor.create_region(&self.qh, ());
        region.add(0, (height - shown) as i32, width as i32, shown as i32);
        surface.set_input_region(Some(&region));
        surface.set_opaque_region(Some(&region));
        region.destroy();
        panel.frame = self.reveal.animating().then(|| (surface.frame(&self.qh, ()), now));
        surface.commit();
        self.needs_frame = false;
    }

    /// A point of the surface as the board sees it: while the panel is
    /// still sliding, its picture starts lower.
    fn on_board(&self, x: f64, y: f64) -> (f32, f32) {
        let hidden = self.board.placement().map_or(0, |p| p.height - self.reveal.shown_height(p.height));
        (x as f32, y as f32 - hidden as f32)
    }

    fn pointer_down(&mut self, pointer: i32, x: f64, y: f64) {
        let (x, y) = self.on_board(x, y);
        self.board.down(pointer, x, y, self.now());
        self.sync();
    }

    fn pointer_moved(&mut self, pointer: i32, x: f64, y: f64) {
        let (x, y) = self.on_board(x, y);
        self.board.moved(pointer, x, y, self.now());
        self.sync();
    }

    fn pointer_up(&mut self, pointer: i32) {
        self.board.up(pointer, self.now());
        self.sync();
    }

    fn pointer_cancelled(&mut self) {
        self.board.cancel();
        self.sync();
    }
}

impl Dispatch<WlRegistry, ()> for App {
    fn event(app: &mut Self, registry: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_registry::Event::Global { name, interface, version } = event else { return };
        match interface.as_str() {
            "wl_compositor" if version >= 4 => app.compositor = Some(registry.bind(name, 4, qh, ())),
            "wl_shm" => app.shm = Some(registry.bind(name, 1, qh, ())),
            "wl_seat" if app.seat.is_none() => app.seat = Some(registry.bind(name, version.min(5), qh, ())),
            // The first screen; choosing among several comes later.
            "wl_output" if app.screen.output.is_none() => {
                let output: WlOutput = registry.bind(name, version.min(2), qh, ());
                if let Some(manager) = &app.xdg_outputs {
                    app.screen.xdg = Some(manager.get_xdg_output(&output, qh, ()));
                }
                app.screen.output = Some(output);
            }
            "zxdg_output_manager_v1" => {
                let manager: ZxdgOutputManagerV1 = registry.bind(name, version.min(3), qh, ());
                if let (Some(output), None) = (&app.screen.output, &app.screen.xdg) {
                    app.screen.xdg = Some(manager.get_xdg_output(output, qh, ()));
                }
                app.xdg_outputs = Some(manager);
            }
            "wp_viewporter" => app.viewporter = Some(registry.bind(name, 1, qh, ())),
            "wp_fractional_scale_manager_v1" => app.fractional_scales = Some(registry.bind(name, 1, qh, ())),
            "zwp_input_method_v1" => app.input_method = Some(registry.bind(name, 1, qh, ())),
            "zwp_input_panel_v1" => app.input_panel = Some(registry.bind(name, 1, qh, ())),
            "ext_data_control_manager_v1" => app.data_control = Some(registry.bind(name, 1, qh, ())),
            "org_kde_kwin_fake_input" if version >= crate::fakeinput::MIN_VERSION && app.fake_input.is_none() => {
                let proxy: OrgKdeKwinFakeInput = registry.bind(name, version.min(6), qh, ());
                app.fake_input = Some(FakeInput::new(proxy));
                app.board.set_chords(true);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, ()> for App {
    fn event(app: &mut Self, _: &WlOutput, event: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_output::Event::Geometry { transform, .. } => {
                use wl_output::Transform as T;
                app.screen.sideways = matches!(transform, WEnum::Value(T::_90 | T::_270 | T::Flipped90 | T::Flipped270));
            }
            wl_output::Event::Mode { flags: WEnum::Value(flags), width, height, .. } if flags.contains(wl_output::Mode::Current) => {
                app.screen.mode = (width, height);
            }
            wl_output::Event::Scale { factor } => app.screen.integer_scale = factor,
            _ => {}
        }
        app.needs_layout = true;
    }
}

impl Dispatch<ZxdgOutputV1, ()> for App {
    fn event(app: &mut Self, _: &ZxdgOutputV1, event: zxdg_output_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let zxdg_output_v1::Event::LogicalSize { width, height } = event {
            app.screen.logical = Some((width, height));
            app.needs_layout = true;
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for App {
    fn event(app: &mut Self, _: &WpFractionalScaleV1, event: wp_fractional_scale_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            app.preferred_scale = scale;
            app.needs_layout = true;
        }
    }
}

impl Dispatch<WlSeat, ()> for App {
    fn event(app: &mut Self, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(capabilities) } = event else { return };
        if capabilities.contains(wl_seat::Capability::Touch) && app.touch.is_none() {
            app.touch = Some(seat.get_touch(qh, ()));
        }
        if capabilities.contains(wl_seat::Capability::Pointer) && app.pointer.is_none() {
            app.pointer = Some(seat.get_pointer(qh, ()));
        }
    }
}

impl Dispatch<WlTouch, ()> for App {
    fn event(app: &mut Self, _: &WlTouch, event: wl_touch::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_touch::Event::Down { id, x, y, .. } => app.pointer_down(id, x, y),
            wl_touch::Event::Motion { id, x, y, .. } => app.pointer_moved(id, x, y),
            wl_touch::Event::Up { id, .. } => app.pointer_up(id),
            wl_touch::Event::Cancel => app.pointer_cancelled(),
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for App {
    fn event(app: &mut Self, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_pointer::Event::Enter { surface_x, surface_y, .. } => app.pointer_at = (surface_x, surface_y),
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
                app.pointer_at = (surface_x, surface_y);
                app.pointer_moved(MOUSE, surface_x, surface_y);
            }
            wl_pointer::Event::Button { button: BTN_LEFT, state: WEnum::Value(state), .. } => match state {
                wl_pointer::ButtonState::Pressed => app.pointer_down(MOUSE, app.pointer_at.0, app.pointer_at.1),
                wl_pointer::ButtonState::Released => app.pointer_up(MOUSE),
                _ => {}
            },
            wl_pointer::Event::Leave { .. } => app.pointer_cancelled(),
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodV1, ()> for App {
    fn event(app: &mut Self, _: &ZwpInputMethodV1, event: zwp_input_method_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let now = app.now();
        match event {
            zwp_input_method_v1::Event::Activate { id } => {
                // After deactivate, or when replaced, a context must be destroyed.
                if let Some(old) = app.context.replace(id) {
                    old.destroy();
                }
                app.serial = 0;
                app.kwin_holds_preedit = false;
                app.board.new_field();
                app.visibility.set_active(true, now);
            }
            // An older context was destroyed when its successor came.
            zwp_input_method_v1::Event::Deactivate { context } if app.context.as_ref() == Some(&context) => {
                app.context = None;
                app.board.leave_field(now);
                app.visibility.set_active(false, now);
                context.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(App, ZwpInputMethodV1, [
        zwp_input_method_v1::EVT_ACTIVATE_OPCODE => (ZwpInputMethodContextV1, ()),
    ]);
}

impl Dispatch<ZwpInputMethodContextV1, ()> for App {
    fn event(
        app: &mut Self,
        context: &ZwpInputMethodContextV1,
        event: zwp_input_method_context_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if app.context.as_ref() != Some(context) {
            return;
        }
        match event {
            zwp_input_method_context_v1::Event::CommitState { serial } => app.serial = serial,
            zwp_input_method_context_v1::Event::SurroundingText { text, cursor, anchor } => {
                app.board.set_surrounding(&text, cursor as usize, anchor as usize, app.now())
            }
            // The user touched the text or focus moved: KWin has committed
            // the composition itself.
            zwp_input_method_context_v1::Event::Reset => {
                app.kwin_holds_preedit = false;
                app.board.reset();
            }
            zwp_input_method_context_v1::Event::ContentType { hint, purpose } => app.board.set_content_type(hint, purpose),
            _ => {}
        }
        app.sync();
    }
}

impl Dispatch<WlBuffer, BufferId> for App {
    fn event(app: &mut Self, _: &WlBuffer, event: wl_buffer::Event, id: &BufferId, _: &Connection, _: &QueueHandle<Self>) {
        if let (wl_buffer::Event::Release, Some(pool)) = (event, &mut app.pool) {
            if pool.id == id.pool {
                pool.slots[id.slot].busy = false;
            }
        }
    }
}

impl Dispatch<WlCallback, ()> for App {
    fn event(app: &mut Self, callback: &WlCallback, event: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let (wl_callback::Event::Done { .. }, Some(panel)) = (event, &mut app.panel) {
            if panel.frame.as_ref().is_some_and(|(pending, _)| pending == callback) {
                panel.frame = None;
            }
        }
    }
}

delegate_noop!(App: WlCompositor);
delegate_noop!(App: ignore WlShm);
delegate_noop!(App: WlShmPool);
delegate_noop!(App: ignore WlSurface);
delegate_noop!(App: WlRegion);
delegate_noop!(App: ZxdgOutputManagerV1);
delegate_noop!(App: WpViewporter);
delegate_noop!(App: WpViewport);
delegate_noop!(App: WpFractionalScaleManagerV1);
delegate_noop!(App: ZwpInputPanelV1);
delegate_noop!(App: ZwpInputPanelSurfaceV1);

/// The settings; on the very first start the Qt version's, with what it
/// learned (its file is only read).
fn first_settings(store: &Store, paths: &Paths) -> Settings {
    let (settings, qt) = store.load();
    if let Some(entries) = qt {
        if let Some(dir) = &paths.learning {
            let languages = import_qt_learning(dir, &entries);
            if !languages.is_empty() {
                eprintln!("tastra: learned words of the Qt version taken over ({})", languages.join(", "));
            }
        }
        match store.save(&settings) {
            Ok(()) => eprintln!("tastra: settings of the Qt version taken over into {}", store.file.display()),
            Err(error) => eprintln!("tastra: settings not saved to {}: {error}", store.file.display()),
        }
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_start_takes_over_the_qt_version() {
        let dir = std::env::temp_dir().join(format!("tastra-first-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("config/tastra")).unwrap();
        let qt = include_str!("../../tastra-core/tests/data/qt-tastra.conf");
        std::fs::write(dir.join("config/tastra/tastra.conf"), qt).unwrap();
        let store = Store::in_dir(&dir.join("config"));
        let paths = Paths { learning: Some(dir.join("learned")), ..Paths::default() };

        let settings = first_settings(&store, &paths);
        assert_eq!(settings.language, "ru");
        assert!(store.file.is_file(), "kept in its own file");
        assert!(dir.join("learned/ru.tsv").is_file() && dir.join("learned/en.tsv").is_file());

        // Later starts read only their own file.
        std::fs::write(dir.join("learned/ru.tsv"), "w\tkept\t3\n").unwrap();
        let mut changed = settings.clone();
        changed.language = "uk".into();
        store.save(&changed).unwrap();
        assert_eq!(first_settings(&store, &paths).language, "uk");
        assert_eq!(std::fs::read_to_string(dir.join("learned/ru.tsv")).unwrap(), "w\tkept\t3\n", "not imported twice");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
