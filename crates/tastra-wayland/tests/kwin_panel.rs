// SPDX-License-Identifier: GPL-3.0-or-later

//! The keyboard against a small compositor that speaks KWin's side of
//! `zwp_input_method_v1` and `zwp_input_panel_v1`: the panel slides in, keys
//! type, the panel slides out. Run with `TASTRA_TEST_DUMP=<dir>` to keep the
//! pictures the keyboard sent.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

use tastra_core::board::Board;
use tastra_core::editing_panel::Button;
use tastra_core::geometry::{Metrics, Placement};
use tastra_core::model::Action;
use wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1::ExtDataControlDeviceV1,
    ext_data_control_manager_v1::{self, ExtDataControlManagerV1},
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::ExtDataControlSourceV1,
};
use wayland_protocols::wp::fractional_scale::v1::server::{
    wp_fractional_scale_manager_v1::{self, WpFractionalScaleManagerV1},
    wp_fractional_scale_v1::WpFractionalScaleV1,
};
use wayland_protocols::wp::input_method::zv1::server::{
    zwp_input_method_context_v1::{self, ZwpInputMethodContextV1},
    zwp_input_method_v1::ZwpInputMethodV1,
    zwp_input_panel_surface_v1::ZwpInputPanelSurfaceV1,
    zwp_input_panel_v1::{self, ZwpInputPanelV1},
};
use wayland_protocols::wp::viewporter::server::{
    wp_viewport::{self, WpViewport},
    wp_viewporter::{self, WpViewporter},
};
use wayland_protocols::xdg::xdg_output::zv1::server::{
    zxdg_output_manager_v1::{self, ZxdgOutputManagerV1},
    zxdg_output_v1::ZxdgOutputV1,
};
use wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use wayland_server::protocol::{
    wl_buffer::WlBuffer,
    wl_callback::WlCallback,
    wl_compositor::{self, WlCompositor},
    wl_output::{self, WlOutput},
    wl_region::{self, WlRegion},
    wl_seat::{self, WlSeat},
    wl_shm::{self, WlShm},
    wl_shm_pool::{self, WlShmPool},
    wl_surface::{self, WlSurface},
    wl_touch::WlTouch,
};
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource};

type Rect = (i32, i32, i32, i32);

/// KWin's fake input, the compositor's side.
#[allow(dead_code, non_camel_case_types, non_upper_case_globals, unused_imports, clippy::all)]
mod fake_input {
    use wayland_server;
    use wayland_server::protocol::*;

    pub mod __interfaces {
        use wayland_server::backend as wayland_backend;
        use wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../../protocols/fake-input.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../../protocols/fake-input.xml");
}
use fake_input::org_kde_kwin_fake_input::{self, OrgKdeKwinFakeInput};

#[derive(Clone)]
struct BufferInfo {
    file: Arc<File>,
    offset: usize,
    width: u32,
    height: u32,
    stride: usize,
}

impl BufferInfo {
    fn pixels(&self) -> Vec<u8> {
        let mut data = vec![0; self.stride * self.height as usize];
        self.file.read_exact_at(&mut data, self.offset as u64).unwrap();
        data
    }

    /// Blue, green, red, alpha at a device pixel.
    fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let at = y as usize * self.stride + x as usize * 4;
        self.pixels()[at..at + 4].try_into().unwrap()
    }
}

#[derive(Debug, PartialEq)]
enum Sent {
    Text(u32, String),
    Preedit(u32, String, String),
    Keysym(u32, u32, u32),
    /// A key of the fake keyboard: keysym, pressed.
    Fake(u32, u32),
}

#[derive(Default)]
struct Pending {
    buffer: Option<WlBuffer>,
    input: Option<Rect>,
    frames: Vec<WlCallback>,
}

/// What the compositor knows and remembers.
#[derive(Default)]
struct Server {
    /// Offer xdg-output, viewporter and a fractional scale of 1.5.
    fractional: bool,
    input_method: Option<ZwpInputMethodV1>,
    /// The keyboard's clipboard device, and what a copy holds.
    clipboard_device: Option<ExtDataControlDeviceV1>,
    copied: Vec<u8>,
    touch: Option<WlTouch>,
    surface: Option<WlSurface>,
    panels: u32,
    surfaces_destroyed: u32,
    contexts_destroyed: u32,
    pending: Pending,
    buffer: Option<(WlBuffer, BufferInfo)>,
    buffer_scale: i32,
    viewport: Option<(i32, i32)>,
    /// The input region after every commit.
    inputs: Vec<Rect>,
    sent: Vec<Sent>,
}

struct NoData;
impl ClientData for NoData {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}

macro_rules! global {
    ($interface:ty, |$state:ident, $resource:ident| $body:block) => {
        impl GlobalDispatch<$interface, ()> for Server {
            fn bind($state: &mut Self, _: &DisplayHandle, _: &Client, new: New<$interface>, _: &(), init: &mut DataInit<'_, Self>) {
                let $resource = init.init(new, ());
                $body
            }
        }
    };
}

macro_rules! silent {
    ($($interface:ty: $data:ty),* $(,)?) => {$(
        impl Dispatch<$interface, $data> for Server {
            fn request(_: &mut Self, _: &Client, _: &$interface, _: <$interface as Resource>::Request, _: &$data, _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
        }
    )*};
}

global!(WlCompositor, |_state, _resource| {});
global!(WlShm, |_state, shm| { shm.format(wl_shm::Format::Argb8888) });
global!(WlSeat, |_state, seat| { seat.capabilities(wl_seat::Capability::Touch) });
global!(ZwpInputMethodV1, |state, resource| { state.input_method = Some(resource) });
global!(ZwpInputPanelV1, |_state, _resource| {});
global!(ZxdgOutputManagerV1, |_state, _resource| {});
global!(WpViewporter, |_state, _resource| {});
global!(WpFractionalScaleManagerV1, |_state, _resource| {});
global!(WlOutput, |state, output| {
    let (w, h, scale) = if state.fractional { (2560, 1600, 2) } else { (1280, 800, 1) };
    output.geometry(0, 0, 300, 190, wl_output::Subpixel::Unknown, "Test".into(), "Screen".into(), wl_output::Transform::Normal);
    output.mode(wl_output::Mode::Current, w, h, 60000);
    output.scale(scale);
    output.done();
});

global!(ExtDataControlManagerV1, |_state, _resource| {});
global!(OrgKdeKwinFakeInput, |_state, _resource| {});

impl Dispatch<OrgKdeKwinFakeInput, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &OrgKdeKwinFakeInput,
        request: org_kde_kwin_fake_input::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let org_kde_kwin_fake_input::Request::KeyboardKeysym { keysym, state: pressed } = request {
            state.sent.push(Sent::Fake(keysym, pressed));
        }
    }
}
silent!(ExtDataControlDeviceV1: (), ExtDataControlSourceV1: ());

impl Dispatch<ExtDataControlManagerV1, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtDataControlManagerV1,
        request: ext_data_control_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            ext_data_control_manager_v1::Request::GetDataDevice { id, .. } => state.clipboard_device = Some(init.init(id, ())),
            ext_data_control_manager_v1::Request::CreateDataSource { id } => {
                init.init(id, ());
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtDataControlOfferV1, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtDataControlOfferV1,
        request: ext_data_control_offer_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let ext_data_control_offer_v1::Request::Receive { fd, .. } = request {
            // The copying application writes and closes its end.
            std::io::Write::write_all(&mut File::from(fd), &state.copied).unwrap();
        }
    }
}

silent!(WlOutput: (), WlCallback: (), WlBuffer: BufferInfo, WlTouch: (), ZwpInputMethodV1: (), ZxdgOutputV1: (), WpFractionalScaleV1: (), ZwpInputPanelSurfaceV1: ());

impl Dispatch<WlCompositor, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WlCompositor,
        request: wl_compositor::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_compositor::Request::CreateSurface { id } => {
                state.surface = Some(init.init(id, ()));
                state.pending = Pending::default();
                state.buffer_scale = 1;
                state.viewport = None;
            }
            wl_compositor::Request::CreateRegion { id } => {
                init.init(id, Mutex::new(Vec::new()));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlRegion, Mutex<Vec<Rect>>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlRegion,
        request: wl_region::Request,
        rects: &Mutex<Vec<Rect>>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wl_region::Request::Add { x, y, width, height } = request {
            rects.lock().unwrap().push((x, y, width, height));
        }
    }
}

impl Dispatch<WlSurface, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WlSurface,
        request: wl_surface::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_surface::Request::Attach { buffer, .. } => state.pending.buffer = buffer,
            wl_surface::Request::SetInputRegion { region: Some(region) } => {
                let rects = region.data::<Mutex<Vec<Rect>>>().unwrap().lock().unwrap();
                assert_eq!(rects.len(), 1, "one rectangle: KWin uses the bounding box");
                state.pending.input = Some(rects[0]);
            }
            wl_surface::Request::SetBufferScale { scale } => state.buffer_scale = scale,
            wl_surface::Request::Frame { callback } => state.pending.frames.push(init.init(callback, ())),
            wl_surface::Request::Commit => {
                let pending = std::mem::take(&mut state.pending);
                if let Some(buffer) = pending.buffer {
                    let info = buffer.data::<BufferInfo>().unwrap().clone();
                    if let Some((old, _)) = state.buffer.replace((buffer.clone(), info)) {
                        if old != buffer {
                            old.release();
                        }
                    }
                }
                if let Some(input) = pending.input {
                    assert!(input.2 > 0 && input.3 > 0, "an empty input region means the whole surface");
                    state.inputs.push(input);
                }
                for frame in pending.frames {
                    frame.done(0);
                }
            }
            wl_surface::Request::Destroy => {
                state.surface = None;
                state.buffer = None;
                state.surfaces_destroyed += 1;
            }
            _ => {}
        }
    }
}

impl Dispatch<WlShmPool, Arc<File>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlShmPool,
        request: wl_shm_pool::Request,
        file: &Arc<File>,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_shm_pool::Request::CreateBuffer { id, offset, width, height, stride, format } = request {
            assert_eq!(format.into_result().unwrap(), wl_shm::Format::Argb8888);
            init.init(
                id,
                BufferInfo {
                    file: file.clone(),
                    offset: offset as usize,
                    width: width as u32,
                    height: height as u32,
                    stride: stride as usize,
                },
            );
        }
    }
}

impl Dispatch<WlSeat, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WlSeat,
        request: wl_seat::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_seat::Request::GetTouch { id } = request {
            state.touch = Some(init.init(id, ()));
        }
    }
}

impl Dispatch<ZwpInputPanelV1, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpInputPanelV1,
        request: zwp_input_panel_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_input_panel_v1::Request::GetInputPanelSurface { id, .. } = request {
            init.init(id, ());
            state.panels += 1;
        }
    }
}

impl Dispatch<ZwpInputMethodContextV1, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpInputMethodContextV1,
        request: zwp_input_method_context_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwp_input_method_context_v1::Request::CommitString { serial, text } => state.sent.push(Sent::Text(serial, text)),
            zwp_input_method_context_v1::Request::PreeditString { serial, text, commit } => {
                state.sent.push(Sent::Preedit(serial, text, commit))
            }
            zwp_input_method_context_v1::Request::Keysym { serial, sym, state: pressed, .. } => {
                state.sent.push(Sent::Keysym(serial, sym, pressed))
            }
            zwp_input_method_context_v1::Request::Destroy => state.contexts_destroyed += 1,
            _ => {}
        }
    }
}

impl Dispatch<ZxdgOutputManagerV1, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZxdgOutputManagerV1,
        request: zxdg_output_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zxdg_output_manager_v1::Request::GetXdgOutput { id, .. } = request {
            let output = init.init(id, ());
            output.logical_position(0, 0);
            output.logical_size(1707, 1067);
            output.done();
        }
    }
}

impl Dispatch<WpViewporter, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpViewporter,
        request: wp_viewporter::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wp_viewporter::Request::GetViewport { id, .. } = request {
            init.init(id, ());
        }
    }
}

impl Dispatch<WpViewport, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WpViewport,
        request: wp_viewport::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wp_viewport::Request::SetDestination { width, height } = request {
            state.viewport = Some((width, height));
        }
    }
}

impl Dispatch<WpFractionalScaleManagerV1, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpFractionalScaleManagerV1,
        request: wp_fractional_scale_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wp_fractional_scale_manager_v1::Request::GetFractionalScale { id, .. } = request {
            init.init(id, ()).preferred_scale(180);
        }
    }
}

impl Dispatch<WlShm, ()> for Server {
    fn request(_: &mut Self, _: &Client, _: &WlShm, request: wl_shm::Request, _: &(), _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
        if let wl_shm::Request::CreatePool { id, fd, .. } = request {
            init.init(id, Arc::new(File::from(fd)));
        }
    }
}

/// The compositor with one keyboard connected to it.
struct Harness {
    display: Display<Server>,
    server: Server,
    keys: Placement,
    scale: f32,
    serial: u32,
    client: Option<std::thread::JoinHandle<()>>,
}

impl Harness {
    fn new(fractional: bool) -> Harness {
        // Half of Plasma's animation time: a slide of 100 ms.
        static CONFIG: Once = Once::new();
        CONFIG.call_once(|| {
            let dir = std::env::temp_dir().join(format!("tastra-test-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("kdeglobals"), "[KDE]\nAnimationDurationFactor=0.5\n").unwrap();
            std::env::set_var("XDG_CONFIG_HOME", &dir);
            // No words of this machine: the built-in ones only, and nothing
            // learned is written outside the test's folder.
            std::env::set_var("XDG_DATA_HOME", &dir);
            std::env::set_var("TASTRA_DICTIONARY_DIRS", &dir);
            std::env::set_var("TASTRA_DATA_DIR", &dir);
        });

        let display = Display::<Server>::new().unwrap();
        let handle = display.handle();
        handle.create_global::<Server, WlCompositor, ()>(4, ());
        handle.create_global::<Server, WlShm, ()>(1, ());
        handle.create_global::<Server, WlSeat, ()>(5, ());
        handle.create_global::<Server, WlOutput, ()>(2, ());
        handle.create_global::<Server, ZwpInputMethodV1, ()>(1, ());
        handle.create_global::<Server, ZwpInputPanelV1, ()>(1, ());
        handle.create_global::<Server, ExtDataControlManagerV1, ()>(1, ());
        handle.create_global::<Server, OrgKdeKwinFakeInput, ()>(6, ());
        if fractional {
            handle.create_global::<Server, ZxdgOutputManagerV1, ()>(3, ());
            handle.create_global::<Server, WpViewporter, ()>(1, ());
            handle.create_global::<Server, WpFractionalScaleManagerV1, ()>(1, ());
        }
        let (ours, theirs) = UnixStream::pair().unwrap();
        display.handle().insert_client(ours, Arc::new(NoData)).unwrap();
        let client = std::thread::spawn(move || {
            let conn = wayland_client::Connection::from_socket(theirs).unwrap();
            // Ends with an error when the compositor goes away.
            let error = tastra_wayland::kwin::run(conn).unwrap_err();
            eprintln!("keyboard ended: {error}");
        });

        let (width, height, scale) = if fractional { (1707, 1067, 1.5) } else { (1280, 800, 1.0) };
        // Where the keys are: the same board the keyboard lays out.
        let mut board = Board::default();
        board.resize(width, Metrics::for_screen(width, height));
        let keys = board.placement().unwrap().clone();
        let server = Server { fractional, ..Server::default() };
        Harness { display, server, keys, scale, serial: 0, client: Some(client) }
    }

    /// Lets the compositor and the keyboard talk until `done`.
    fn until(&mut self, what: &str, done: impl Fn(&Server) -> bool) {
        let start = Instant::now();
        loop {
            self.display.dispatch_clients(&mut self.server).unwrap();
            self.display.flush_clients().unwrap();
            if done(&self.server) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn wait(&mut self, time: Duration) {
        let start = Instant::now();
        while start.elapsed() < time {
            self.display.dispatch_clients(&mut self.server).unwrap();
            self.display.flush_clients().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn activate(&mut self, serial: u32) -> ZwpInputMethodContextV1 {
        let method = self.server.input_method.clone().unwrap();
        let context =
            method.client().unwrap().create_resource::<ZwpInputMethodContextV1, (), Server>(&self.display.handle(), 1, ()).unwrap();
        method.activate(&context);
        context.commit_state(serial);
        context
    }

    fn full(&self) -> Rect {
        (0, 0, self.keys.width as i32, self.keys.height as i32)
    }

    fn until_up(&mut self) {
        let full = self.full();
        self.until("the panel fully up", |s| s.inputs.last() == Some(&full));
    }

    fn centre(&self, action: Action) -> (f64, f64) {
        let rect = self.keys.keys.iter().find(|placed| placed.key.action == action).unwrap().rect;
        ((rect.x + rect.w / 2.0) as f64, (rect.y + rect.h / 2.0) as f64)
    }

    fn down(&mut self, finger: i32, action: Action) {
        let (x, y) = self.centre(action);
        let (touch, surface) = (self.server.touch.clone().unwrap(), self.server.surface.clone().unwrap());
        self.serial += 1;
        touch.down(self.serial, 0, &surface, finger, x, y);
        touch.frame();
    }

    fn slide(&mut self, finger: i32, action: Action) {
        let (x, y) = self.centre(action);
        let touch = self.server.touch.clone().unwrap();
        touch.motion(0, finger, x, y);
        touch.frame();
    }

    fn up(&mut self, finger: i32) {
        let touch = self.server.touch.clone().unwrap();
        self.serial += 1;
        touch.up(self.serial, 0, finger);
        touch.frame();
    }

    fn tap(&mut self, action: Action) {
        self.down(0, action);
        self.up(0);
    }

    fn until_sent(&mut self, count: usize) {
        self.until("text from the keyboard", |s| s.sent.len() >= count);
    }

    /// The colour in the on-screen buffer, a little inside a key's left edge
    /// (away from the letter).
    fn key_colour(&self, action: Action) -> [u8; 4] {
        let rect = self.keys.keys.iter().find(|placed| placed.key.action == action).unwrap().rect;
        let (x, y) = ((rect.x + 6.0) * self.scale, (rect.y + rect.h / 2.0) * self.scale);
        self.server.buffer.as_ref().unwrap().1.pixel(x as u32, y as u32)
    }

    fn dump(&self, name: &str) {
        let Some(dir) = std::env::var_os("TASTRA_TEST_DUMP") else { return };
        let info = &self.server.buffer.as_ref().unwrap().1;
        let mut data = info.pixels();
        for pixel in data.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let size = tiny_skia::IntSize::from_wh(info.width, info.height).unwrap();
        let file = std::path::Path::new(&dir).join(format!("{name}-{}.png", if self.server.fractional { "1.5x" } else { "1x" }));
        tiny_skia::Pixmap::from_vec(data, size).unwrap().save_png(file).unwrap();
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        // Closing the connection ends the keyboard.
        drop(std::mem::replace(&mut self.display, Display::new().unwrap()));
        if let Some(client) = self.client.take() {
            client.join().unwrap();
        }
    }
}

fn ch(c: char) -> Action {
    Action::Text(c.to_string())
}

const KEY: [u8; 4] = [0x43, 0x40, 0x3c, 0xff];
const PRESSED: [u8; 4] = [0x6a, 0x65, 0x60, 0xff];
const BACKGROUND: [u8; 4] = [0x24, 0x21, 0x20, 0xff];

fn scenario(fractional: bool) {
    let mut h = Harness::new(fractional);
    h.until("the keyboard to connect", |s| s.input_method.is_some() && s.touch.is_some());
    assert_eq!(h.server.panels, 0, "no panel before a text field asks");

    // A text field takes the focus: the panel slides in.
    let first = h.activate(7);
    h.until_up();
    let (width, height) = (h.keys.width as i32, h.keys.height as i32);
    assert_eq!(height, 323);
    let inputs = h.server.inputs.clone();
    assert_eq!(inputs[0], (0, height - 1, width, 1), "the slide starts one row high");
    for pair in inputs.windows(2) {
        assert!(pair[1].3 >= pair[0].3, "the panel only rises: {inputs:?}");
    }
    for input in &inputs {
        assert_eq!((input.0, input.1 + input.3, input.2), (0, height, width), "the region stays at the bottom: {input:?}");
    }
    let mut steps: Vec<i32> = inputs.iter().map(|input| input.3).collect();
    steps.dedup();
    assert!(steps.len() >= 4, "a slide, not a jump: {steps:?}");

    let buffer = h.server.buffer.as_ref().unwrap().1.clone();
    if fractional {
        assert_eq!((buffer.width, buffer.height), (2561, 485), "drawn at 1.5");
        assert_eq!(h.server.viewport, Some((width, height)));
        assert_eq!(h.server.buffer_scale, 1);
    } else {
        assert_eq!((buffer.width, buffer.height), (1280, 323));
    }
    assert_eq!(buffer.pixel(0, 0), BACKGROUND);
    assert_eq!(buffer.pixel(buffer.width - 1, buffer.height - 1), BACKGROUND);
    assert_eq!(h.key_colour(ch('q')), KEY);
    h.dump("up");

    // Letters, with the serial of the field's last state.
    h.tap(ch('q'));
    h.until_sent(1);
    h.tap(Action::Shift);
    h.tap(ch('a'));
    h.tap(ch('b'));
    h.until_sent(3);
    // Two thumbs: the second lands before the first lifts.
    h.down(1, ch('h'));
    h.down(2, ch('i'));
    h.up(1);
    h.up(2);
    h.until_sent(5);
    // Landing on one key and sliding to its neighbour reads as no glided
    // word: a tap that rolled, which types the key it landed on.
    h.down(0, ch('z'));
    h.slide(0, ch('x'));
    h.up(0);
    h.tap(Action::Space);
    h.tap(Action::Backspace);
    h.tap(Action::Enter);
    h.until_sent(11);
    let text = |s: &str| Sent::Text(7, s.into());
    assert_eq!(
        h.server.sent,
        vec![
            text("Q"), // a new field starts a sentence
            text("A"),
            text("b"),
            text("h"),
            text("i"),
            text("z"),
            text(" "),
            Sent::Keysym(7, 0xff08, 1),
            Sent::Keysym(7, 0xff08, 0),
            Sent::Keysym(7, 0xff0d, 1),
            Sent::Keysym(7, 0xff0d, 0),
        ]
    );

    // A held key lights up and goes dark again; only then is it typed.
    h.down(0, ch('q'));
    let pressed = |h: &Harness| h.key_colour(ch('q'));
    let start = Instant::now();
    while pressed(&h) != PRESSED {
        assert!(start.elapsed() < Duration::from_secs(5), "the held key never lit up");
        h.wait(Duration::from_millis(2));
    }
    assert_eq!(h.key_colour(ch('w')), KEY);
    h.dump("pressed");
    assert_eq!(h.server.sent.len(), 11);
    h.up(0);
    h.until_sent(12);
    while pressed(&h) != KEY {
        assert!(start.elapsed() < Duration::from_secs(5), "the key stayed lit");
        h.wait(Duration::from_millis(2));
    }

    // Holding a letter opens its choices; lifting takes the first one.
    h.down(0, ch('e'));
    h.wait(Duration::from_millis(450));
    assert_eq!(h.server.sent.len(), 12);
    h.dump("choices");
    h.up(0);
    h.until_sent(13);
    assert_eq!(h.server.sent[12], text("3"));

    // Backspace deletes on touch and goes on deleting while held.
    h.down(0, Action::Backspace);
    h.wait(Duration::from_millis(600));
    h.up(0);
    h.wait(Duration::from_millis(100));
    let deleted = h.server.sent[13..].iter().filter(|sent| **sent == Sent::Keysym(7, 0xff08, 1)).count();
    assert!((4..=7).contains(&deleted), "once, then every 75 ms after 300 ms: {deleted}");
    assert_eq!(h.server.sent.len(), 13 + 2 * deleted);

    // The field loses the focus: after the grace time the panel slides out
    // and its surface goes.
    let before = h.server.inputs.len();
    first.deactivate_from(&h);
    h.until("the panel to leave", |s| s.surfaces_destroyed == 1);
    assert_eq!(h.server.contexts_destroyed, 1);
    let leaving: Vec<i32> = h.server.inputs[before..].iter().map(|input| input.3).collect();
    assert!(leaving.len() >= 3 && leaving.windows(2).all(|pair| pair[1] <= pair[0]), "slides down: {leaving:?}");

    // Focus moving between two fields: the panel stays where it is.
    let second = h.activate(8);
    h.until("a second panel", |s| s.panels == 2);
    h.until_up();
    let commits = h.server.inputs.len();
    second.deactivate_from(&h);
    let third = h.activate(9);
    h.wait(Duration::from_millis(500));
    assert_eq!(h.server.surfaces_destroyed, 1, "no hide within the grace time");
    assert_eq!(h.server.panels, 2);
    assert_eq!(h.server.inputs.len(), commits, "nothing redrawn either");

    // The field tells its text: now the word being typed is composed in the
    // field's preedit, and Space commits it and holds the space there. After
    // a commit KWin is told to forget the preedit it would commit itself.
    let sent = h.server.sent.len();
    third.surrounding_text("Hi. ".into(), 4, 4);
    h.tap(ch('k'));
    h.tap(ch('k'));
    h.tap(Action::Space);
    h.until_sent(sent + 5);
    h.dump("composed");
    let preedit = |s: &str| Sent::Preedit(9, s.into(), s.into());
    assert_eq!(h.server.sent[sent..], [preedit("K"), preedit("Kk"), Sent::Text(9, "Kk".into()), preedit(""), preedit(" ")]);
}

trait DeactivateFrom {
    fn deactivate_from(&self, harness: &Harness);
}

impl DeactivateFrom for ZwpInputMethodContextV1 {
    fn deactivate_from(&self, harness: &Harness) {
        harness.server.input_method.as_ref().unwrap().deactivate(self);
    }
}

#[test]
fn panel_at_scale_1() {
    scenario(false);
}

#[test]
fn panel_at_fractional_scale() {
    scenario(true);
}

#[test]
fn the_clipboard_through_data_control() {
    let mut h = Harness::new(false);
    h.until("the keyboard to connect", |s| s.input_method.is_some() && s.touch.is_some());
    let _context = h.activate(1);
    h.until_up();
    h.until("the clipboard device", |s| s.clipboard_device.is_some());
    // An application copies a text with a phone number in it.
    let text = "Call +49 151 2345 6789 today";
    h.server.copied = text.as_bytes().to_vec();
    let device = h.server.clipboard_device.clone().unwrap();
    let offer = device.client().unwrap().create_resource::<ExtDataControlOfferV1, (), Server>(&h.display.handle(), 1, ()).unwrap();
    device.data_offer(&offer);
    offer.offer("text/plain;charset=utf-8".into());
    device.selection(Some(&offer));
    h.wait(Duration::from_millis(200));
    // The strip offers it and its phone number: a tap on the number pastes it.
    let mut board = Board::default();
    board.resize(1280, Metrics::for_screen(1280, 800));
    board.clipboard_changed(tastra_core::clipboard::Content::Text(text.into()), 0);
    let part = board.chips()[1].rect;
    let (touch, surface) = (h.server.touch.clone().unwrap(), h.server.surface.clone().unwrap());
    touch.down(100, 0, &surface, 0, f64::from(part.x + part.w / 2.0), f64::from(part.y + part.h / 2.0));
    touch.frame();
    touch.up(101, 0, 0);
    touch.frame();
    h.until_sent(1);
    assert_eq!(h.server.sent.last(), Some(&Sent::Text(1, "+49 151 2345 6789".into())));
}

#[test]
fn the_editing_panel_sends_shortcuts_through_fake_input() {
    let mut h = Harness::new(false);
    h.until("the keyboard to connect", |s| s.input_method.is_some() && s.touch.is_some());
    let _context = h.activate(1);
    h.until_up();
    // Where the toolbar and the panel's buttons are.
    let mut board = Board::default();
    board.resize(1280, Metrics::for_screen(1280, 800));
    board.set_chords(true);
    let edit = board.tools().iter().find(|tool| tool.id == "text-editing").unwrap().rect;
    board.open_editing();
    let copy = board.editing_panel().unwrap().buttons.iter().find(|b| b.button == Button::Copy).unwrap().rect;
    let (touch, surface) = (h.server.touch.clone().unwrap(), h.server.surface.clone().unwrap());
    for (serial, r) in [(100, edit), (102, copy)] {
        touch.down(serial, 0, &surface, 0, f64::from(r.x + r.w / 2.0), f64::from(r.y + r.h / 2.0));
        touch.frame();
        touch.up(serial + 1, 0, 0);
        touch.frame();
        h.wait(Duration::from_millis(50));
    }
    h.until_sent(4);
    // Ctrl+C: Control_L, c, c, Control_L.
    assert_eq!(h.server.sent, [Sent::Fake(0xffe3, 1), Sent::Fake(0x63, 1), Sent::Fake(0x63, 0), Sent::Fake(0xffe3, 0)]);
}
