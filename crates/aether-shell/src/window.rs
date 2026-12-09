//! The interactive window: winit event loop, one glass panel, real text.
//!
//! Summon (default `Alt+Space`) shows the panel on the pointer's monitor; `Esc`
//! clears the query, then hides the window; losing focus hides it too, which is
//! what a click anywhere outside the panel amounts to. While hidden the window is
//! click-through and absent from the taskbar, so the desktop is untouched.

use aether_core::diagnostics::{self, Level};
use aether_core::{Config, Paths, Store, Tokens};
use aether_glass::reference::Frame;
use aether_glass::{material_for, MaterialId};
use aether_launcher::{self as launcher, Host};
use aether_platform::input::Hotkey;
use aether_renderer::paint::{Canvas, Rect};
use aether_renderer::surface::{Backdrop, Presenter};
use aether_renderer::ui::{compose, SurfaceLayout};
use aether_renderer::SurfaceFace;
use aether_ui::{Effect, Key, Shell};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key as WinitKey, NamedKey};
use winit::window::{Window, WindowId};

const PANEL_W: f32 = 680.0;
const PANEL_H: f32 = 372.0;
const MARGIN: f32 = 6.0;
const CAPTURE_INTERVAL: Duration = Duration::from_millis(150);

/// Options the window needs; the rest of the CLI still runs headless.
#[derive(Debug, Clone)]
pub struct Options {
    pub data_dir: Option<std::path::PathBuf>,
    pub material: Option<String>,
    pub hotkey: Hotkey,
    /// `--smoke`: create the window, present one frame, write the result and exit.
    pub smoke: Option<std::path::PathBuf>,
}

/// Starts the event loop. Returns when the loop exits.
pub fn run(options: Options) -> Result<(), String> {
    let paths = match &options.data_dir {
        Some(root) => Paths::portable(root),
        None => Paths::resolve(),
    };
    let config = Config::load_or_create(&paths).map_err(|e| e.to_string())?;
    let store = Store::open(&paths.database_file()).map_err(|e| e.to_string())?;
    let event_loop = EventLoop::new().map_err(|e| format!("no windowing system: {e}"))?;
    let mut handler = Handler::new(store, config, options);
    handler.attach_tray(paths.data_dir.join("logs").join("aether.log"));
    let smoke = handler.smoke.clone();
    let result = event_loop.run_app(&mut handler).map_err(|e| e.to_string());
    if let Some(path) = smoke {
        let desktop = match handler.desktop.as_ref() {
            Some(desktop) if desktop.framed() => " desktop=presented",
            Some(_) => " desktop=no-frame",
            None => " desktop=unavailable",
        };
        let mut report = if handler.smoke_framed {
            format!(
                "first frame after {} ms ({}){}\n",
                handler.smoke_start.elapsed().as_millis(),
                if handler.software { "software" } else { "gpu" },
                desktop
            )
        } else {
            format!("no frame within the smoke deadline{desktop}\n")
        };
        if let Some(desktop) = handler.desktop.as_ref() {
            report.push_str(&format!("surfaces: {}\n", desktop.describe()));
        }
        if let Some(error) = handler.desktop.as_ref().and_then(|d| d.last_error()) {
            report.push_str(&format!("desktop error: {error}\n"));
        }
        if let Some(error) = &handler.last_render_error {
            report.push_str(&format!("panel error: {error}\n"));
        }
        let _ = std::fs::write(&path, &report);
        diagnostics::log(
            if handler.smoke_framed {
                Level::Info
            } else {
                Level::Error
            },
            format!("smoke: {}", report.trim()),
        );
        if !handler.smoke_framed {
            return Err("first-frame smoke failed".into());
        }
    }
    result
}

struct Handler {
    store: Store,
    config: Config,
    options: Options,
    shell: Shell,
    tokens: Tokens,
    face: Option<SurfaceFace>,
    presenter: Option<Presenter>,
    /// Set when the GPU surface refused to start and GDI paints instead.
    software: bool,
    software_overlay: Option<(u32, u32, Vec<u8>)>,
    software_refused: bool,
    tray: Option<aether_platform::tray::Tray>,
    tray_events: Option<std::sync::mpsc::Receiver<aether_platform::tray::TrayEvent>>,
    window: Option<Arc<Window>>,
    hotkey: Option<aether_platform::HotkeyListener>,
    presses: Option<std::sync::mpsc::Receiver<()>>,
    caption: Option<aether_platform::capture::MonitorCapture>,
    last_capture: Instant,
    shown: bool,
    needs_overlay: bool,
    needs_paint: bool,
    cursor: PhysicalPosition<f64>,
    /// The desktop windows: dock strip and notch card.
    desktop: Option<crate::desktop::Desktop>,
    mods: winit::keyboard::ModifiersState,
    scale: f32,
    size: PhysicalSize<u32>,
    /// Rows the user has summoned; kept for the footer and the layout.
    requests: u64,
    smoke: Option<std::path::PathBuf>,
    smoke_start: Instant,
    smoke_framed: bool,
    /// Consecutive GPU frame failures; two in a row mean the surface is dead.
    render_failures: u32,
    last_render_error: Option<String>,
}

/// Frame failures in a row before the GPU surface is dropped for GDI.
const FALLBACK_AFTER: u32 = 2;

impl Handler {
    fn new(store: Store, config: Config, options: Options) -> Handler {
        let smoke = options.smoke.clone();
        Handler {
            tray: None,
            tray_events: None,
            store,
            config,
            options,
            shell: Shell::new(5),
            tokens: Tokens::default(),
            face: None,
            presenter: None,
            software: false,
            software_overlay: None,
            software_refused: false,
            window: None,
            hotkey: None,
            presses: None,
            caption: None,
            last_capture: Instant::now(),
            shown: false,
            needs_overlay: true,
            needs_paint: true,
            cursor: PhysicalPosition::new(0.0, 0.0),
            desktop: None,
            mods: winit::keyboard::ModifiersState::empty(),
            scale: 1.0,
            size: PhysicalSize::new(1, 1),
            requests: 0,
            smoke,
            smoke_start: Instant::now(),
            smoke_framed: false,
            render_failures: 0,
            last_render_error: None,
        }
    }

    fn material(&self) -> MaterialId {
        let id = self
            .options
            .material
            .clone()
            .unwrap_or_else(|| self.config.appearance.material.clone());
        let (material, _known) = material_for(&id);
        material
    }

    fn layout(&self) -> SurfaceLayout {
        SurfaceLayout::scaled(
            Rect::new(
                MARGIN,
                MARGIN,
                self.size.width as f32 - MARGIN * 2.0,
                self.size.height as f32 - MARGIN * 2.0,
            ),
            self.scale,
        )
    }

    fn panel_frame(&self) -> Frame {
        Frame::window(self.size.width.max(1), self.size.height.max(1))
    }

    /// Adds the notification-area icon; without it the hotkey still works.
    fn attach_tray(&mut self, log_path: std::path::PathBuf) {
        match aether_platform::tray::Tray::spawn(log_path) {
            Ok((tray, events)) => {
                diagnostics::log(Level::Info, "tray icon added");
                self.tray = Some(tray);
                self.tray_events = Some(events);
            }
            Err(e) => {
                diagnostics::log(Level::Warn, format!("tray unavailable: {e}"));
                eprintln!("aether: tray unavailable: {e}");
            }
        }
    }

    fn summon(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        self.requests += 1;
        self.shell.reset();
        self.place(&window);
        window.set_visible(true);
        window.focus_window();
        platform::set_click_through(&window, false);
        self.caption = platform::capture_under_cursor();
        self.shown = true;
        self.needs_overlay = true;
        self.needs_paint = true;
    }

    fn place(&mut self, window: &Window) {
        let scale = platform::scale(window);
        self.scale = scale;
        let size = LogicalSize::new(PANEL_W, PANEL_H).to_physical::<u32>(scale as f64);
        let _ = window.request_inner_size(size);
        self.size = size;
        if let Some(area) = platform::work_area(window) {
            let x = area.x as f64 + (area.width as f64 - size.width as f64).max(0.0) * 0.5;
            let y = area.y as f64 + (area.height as f64 - size.height as f64).max(0.0) * 0.28;
            window.set_outer_position(PhysicalPosition::new(x as i32, y as i32));
        }
    }

    fn hide(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        window.set_visible(false);
        platform::set_click_through(&window, true);
        self.caption = None;
        self.shown = false;
    }

    fn requery(&mut self, query: &str) {
        match launcher::respond(&self.store, &self.config.launcher, query) {
            Ok(response) => self.shell.apply(&response),
            Err(e) => self.shell.set_status(format!("search failed: {e}")),
        }
        self.needs_overlay = true;
        self.needs_paint = true;
    }

    fn carry_out(&mut self, effect: Effect) {
        match effect {
            Effect::None => {}
            Effect::Redraw => {
                self.needs_paint = true;
            }
            Effect::Query(query) => self.requery(&query),
            Effect::Copy(text) => {
                let host = aether_platform::DesktopHost;
                match host.copy_text(&text) {
                    Ok(()) => self.shell.set_status(format!("copied {text}")),
                    Err(e) => self.shell.set_status(format!("copy failed: {e}")),
                }
                self.needs_overlay = true;
            }
            Effect::RunCommand(command) => {
                let host = aether_platform::DesktopHost;
                match host.run_system(command) {
                    Ok(()) => {
                        self.shell.set_status(format!("{} done", command.title()));
                        self.needs_overlay = true;
                    }
                    Err(e) => {
                        self.shell.set_status(format!("failed: {e}"));
                        self.needs_overlay = true;
                    }
                }
            }
            Effect::Activate(index) => self.activate(index),
            Effect::Dismiss => self.hide(),
        }
    }

    fn activate(&mut self, index: usize) {
        let host = aether_platform::DesktopHost;
        let query = self.shell.query();
        if let Some(hit) = self.shell.hits().get(index).cloned() {
            match launcher::activate(&self.store, &host, &query, &hit) {
                Ok(()) => self.shell.set_status(format!("opened {}", hit.title)),
                Err(e) => self.shell.set_status(format!("could not open: {e}")),
            }
        } else if let Some(action) = self
            .shell
            .actions()
            .get(index)
            .or_else(|| self.shell.actions().first())
            .cloned()
        {
            match launcher::execute(&host, &action) {
                Ok(()) => self.shell.set_status("done"),
                Err(e) => self.shell.set_status(format!("failed: {e}")),
            }
        }
        self.needs_overlay = true;
        self.needs_paint = true;
    }

    /// Rebuilds the overlay texture from the shell model.
    fn compose_overlay(&mut self) {
        let size = match self.presenter.as_ref() {
            Some(presenter) => presenter.size(),
            None if self.software => (self.size.width.max(1), self.size.height.max(1)),
            None => return,
        };
        let (width, height) = size;
        let layout = self.layout();
        self.shell.set_viewport(layout.rows_visible);
        let frame = self.shell.frame();
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        {
            let mut canvas = Canvas::new(width, height, &mut rgba);
            compose(
                &mut canvas,
                &layout,
                &frame,
                &self.tokens,
                self.face.as_ref().map(|f| &f.faces),
            );
        }
        if let Some(presenter) = &mut self.presenter {
            presenter.set_overlay(&rgba, width, height);
        } else {
            self.software_overlay = Some((width, height, rgba));
        }
    }

    fn refresh_backdrop(&mut self) {
        if self.last_capture.elapsed() < CAPTURE_INTERVAL {
            return;
        }
        self.last_capture = Instant::now();
        let Some(presenter) = &mut self.presenter else {
            return;
        };
        if let Some(capture) = &mut self.caption {
            match capture.grab() {
                Ok(Some(image)) => {
                    presenter.set_backdrop(&Backdrop::from_rgba(
                        image.width,
                        image.height,
                        image.rgba,
                    ));
                    return;
                }
                Ok(None) => {}
                Err(e) => {
                    eprintln!("aether: capture stopped: {e}");
                    self.caption = None;
                }
            }
        }
        let (width, height) = presenter.size();
        let frame = Frame::window(width, height);
        presenter.set_backdrop(&Backdrop::procedural(&frame));
    }

    fn paint(&mut self) {
        if self.needs_overlay {
            self.compose_overlay();
            self.needs_overlay = false;
        }
        if self.presenter.is_none() {
            self.paint_software();
            return;
        }
        self.refresh_backdrop();
        let frame = self.panel_frame();
        let material = self.material();
        let tokens = self.tokens;
        let rendered = {
            let Some(presenter) = &mut self.presenter else {
                return;
            };
            presenter.render(&frame, material, &tokens)
        };
        match rendered {
            Ok(()) => {
                self.smoke_framed = true;
                self.render_failures = 0;
            }
            Err(error) => self.render_failed(error),
        }
    }

    /// A dead GPU surface is replaced by GDI rather than leaving the panel blank:
    /// a runner, a remote session or an older driver can accept an adapter and
    /// still refuse every frame.
    fn render_failed(&mut self, error: String) {
        self.render_failures += 1;
        if self.last_render_error.as_deref() != Some(error.as_str()) {
            diagnostics::log(Level::Warn, format!("GPU frame failed: {error}"));
            eprintln!("aether: frame failed: {error}");
            self.last_render_error = Some(error.clone());
        }
        if self.render_failures >= FALLBACK_AFTER {
            self.use_software(&error);
        } else if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn use_software(&mut self, reason: &str) {
        if self.software || !cfg!(windows) {
            return;
        }
        diagnostics::log(
            Level::Warn,
            format!("switching to the GDI presenter: {reason}"),
        );
        self.presenter = None;
        self.software = true;
        self.software_refused = false;
        if let Some(window) = &self.window {
            window.set_transparent(false);
            window.request_redraw();
        }
        self.needs_overlay = true;
        self.needs_paint = true;
    }

    /// The GDI fallback: render the material and the overlay on the CPU, then
    /// hand the pixels to the software presenter.
    fn paint_software(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        if !self.software {
            return;
        }
        let Some((width, height, overlay)) = self.software_overlay.take() else {
            return;
        };
        let mut rgba = aether_renderer::render_cpu(&self.panel_frame(), self.material());
        if rgba.len() == overlay.len() {
            for (dst, src) in rgba
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(overlay.as_chunks::<4>().0)
            {
                let alpha = src[3] as u32;
                if alpha == 0 {
                    continue;
                }
                for channel in 0..3 {
                    dst[channel] = ((src[channel] as u32 * alpha
                        + dst[channel] as u32 * (255 - alpha))
                        / 255) as u8;
                }
                dst[3] = 255;
            }
        }
        match aether_platform::software::present(&*window, width, height, &rgba) {
            Ok(()) => {
                self.software_refused = false;
                self.smoke_framed = true;
            }
            Err(e) => {
                if !self.software_refused {
                    self.software_refused = true;
                    diagnostics::log(
                        Level::Warn,
                        format!("software presenter refused a frame: {e}"),
                    );
                    eprintln!("aether: software presenter refused a frame: {e}");
                }
            }
        }
        self.software_overlay = Some((width, height, overlay));
    }

    /// A pending repaint must not wait for the next input event: on a machine
    /// nobody touches, that event never comes and the window stays blank.
    fn schedule_paint(&mut self) {
        if self.needs_paint && self.shown {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            self.needs_paint = false;
        }
    }
}

impl ApplicationHandler for Handler {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        // SAFETY-free: winit reports the window size; the presenter may still fail
        // on a machine without a GPU, in which case the panel renders nothing.
        let window = match event_loop.create_window(
            Window::default_attributes()
                .with_title("AETHER OS")
                .with_visible(false)
                .with_resizable(false)
                .with_decorations(false)
                .with_transparent(true)
                .with_window_level(winit::window::WindowLevel::AlwaysOnTop),
        ) {
            Ok(window) => Arc::new(window),
            Err(e) => {
                eprintln!("aether: no window: {e}");
                event_loop.exit();
                return;
            }
        };
        platform::prepare(&window);
        let size = window.inner_size();
        self.size = size;
        self.scale = platform::scale(&window);
        self.presenter =
            match Presenter::new(Arc::clone(&window), size.width.max(1), size.height.max(1)) {
                Ok(presenter) => Some(presenter),
                Err(e) => {
                    diagnostics::log(Level::Warn, format!("GPU surface unavailable: {e}"));
                    eprintln!("aether: GPU surface unavailable: {e}");
                    if cfg!(windows) {
                        self.software = true;
                        window.set_transparent(false);
                        diagnostics::log(
                            Level::Info,
                            "falling back to the GDI software presenter (no blur or refraction)",
                        );
                        eprintln!("aether: using software rendering (no glass blur)");
                    } else {
                        diagnostics::log(
                            Level::Error,
                            "no software presenter on this platform; the panel will stay blank",
                        );
                    }
                    None
                }
            };
        if let Some(presenter) = &mut self.presenter {
            let frame = Frame::window(size.width.max(1), size.height.max(1));
            presenter.set_backdrop(&Backdrop::procedural(&frame));
        }
        self.window = Some(window);

        match aether_platform::HotkeyListener::spawn(self.options.hotkey) {
            Ok((listener, presses)) => {
                println!("aether: press {} to summon", listener.binding().label());
                self.hotkey = Some(listener);
                self.presses = Some(presses);
            }
            Err(e) => eprintln!("aether: global hotkey unavailable: {e}"),
        }
        // Show once on start so the surface can be inspected immediately.
        self.summon();

        // The dock and notch are separate always-on-top windows; if the event
        // loop refuses them the launcher still works.
        let material = self.material();
        match crate::desktop::Desktop::create(
            event_loop,
            self.tokens,
            material,
            &self.config.desktop,
        ) {
            Some(desktop) => {
                diagnostics::log(Level::Info, "desktop layer: dock and notch windows created");
                desktop.dock_window().request_redraw();
                desktop.card_window().request_redraw();
                self.desktop = Some(desktop);
            }
            None => {
                diagnostics::log(
                    Level::Warn,
                    "desktop layer unavailable; dock and notch disabled",
                );
                eprintln!("aether: desktop layer unavailable; dock and notch disabled");
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let panel_material = self.material();
        if let Some(desktop) = &mut self.desktop {
            if desktop.contains(id) {
                match event {
                    WindowEvent::RedrawRequested => desktop.redraw(id, panel_material),
                    WindowEvent::Resized(size) => desktop.resize(id, size),
                    WindowEvent::CursorMoved { position, .. } => {
                        desktop.cursor = position;
                    }
                    WindowEvent::MouseInput {
                        state: ElementState::Pressed,
                        button: MouseButton::Left,
                        ..
                    } => {
                        let position = desktop.cursor;
                        if let Some(plan) = desktop.pointer(id, position) {
                            desktop.apply(plan);
                        }
                    }
                    WindowEvent::CloseRequested => event_loop.exit(),
                    _ => {}
                }
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_millis(200),
                ));
                return;
            }
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => {
                if self.shown {
                    self.paint();
                }
            }
            WindowEvent::Resized(size) => {
                self.size = size;
                if let Some(presenter) = &mut self.presenter {
                    presenter.resize(size.width.max(1), size.height.max(1));
                }
                self.needs_overlay = true;
                self.needs_paint = true;
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = scale_factor as f32;
                self.needs_overlay = true;
                self.needs_paint = true;
            }
            WindowEvent::Focused(false) => {
                // A click on anything else is the dismissal gesture. The smoke
                // check runs on a machine nobody attends, so it keeps the panel
                // up until its frame has been presented.
                if self.shown && self.smoke.is_none() {
                    self.hide();
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                self.on_key(&event);
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = position;
                if self.shown {
                    let layout = self.layout();
                    if self
                        .shell
                        .hover(position.y as f32, layout.list.y, layout.row_height)
                    {
                        self.needs_overlay = true;
                        self.needs_paint = true;
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if self.shown {
                    let layout = self.layout();
                    let effect =
                        self.shell
                            .click(self.cursor.y as f32, layout.list.y, layout.row_height);
                    self.carry_out(effect);
                }
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.mods = mods.state();
            }
            WindowEvent::Ime(winit::event::Ime::Commit(text)) => {
                let effect = self.shell.handle_text(&text);
                self.carry_out(effect);
            }
            _ => {}
        }
        self.schedule_paint();
        event_loop.set_control_flow(if self.shown {
            ControlFlow::WaitUntil(Instant::now() + CAPTURE_INTERVAL)
        } else {
            ControlFlow::Wait
        });
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(desktop) = &mut self.desktop {
            desktop.tick();
        }
        self.schedule_paint();
        if self.smoke.is_some() {
            let desktop_ready = match &self.desktop {
                Some(desktop) => desktop.framed(),
                None => true,
            };
            if (self.smoke_framed && desktop_ready) || self.smoke_start.elapsed().as_secs() >= 20 {
                event_loop.exit();
                return;
            }
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            if let Some(desktop) = &self.desktop {
                desktop.dock_window().request_redraw();
                desktop.card_window().request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(100),
            ));
        }
        let mut tray_show = false;
        let mut tray_quit = false;
        if let Some(events) = &self.tray_events {
            while let Ok(event) = events.try_recv() {
                match event {
                    aether_platform::tray::TrayEvent::Show => tray_show = true,
                    aether_platform::tray::TrayEvent::Quit => tray_quit = true,
                }
            }
        }
        if tray_quit {
            diagnostics::log(Level::Info, "quit from the tray");
            self.tray = None;
            event_loop.exit();
            return;
        }
        if tray_show {
            self.summon();
            event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + CAPTURE_INTERVAL));
        }
        let mut pending = 0;
        if let Some(presses) = &self.presses {
            while presses.try_recv().is_ok() {
                pending += 1;
            }
        }
        for _ in 0..pending {
            if self.shown {
                self.hide();
            } else {
                self.summon();
            }
            event_loop.set_control_flow(if self.shown {
                ControlFlow::WaitUntil(Instant::now() + CAPTURE_INTERVAL)
            } else {
                ControlFlow::Wait
            });
        }
        if self.shown {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }
}

impl Handler {
    fn on_key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed || !self.shown {
            return;
        }
        let ctrl = self.mods.control_key();
        let alt = self.mods.alt_key();
        if let Some(key) = shell_key(event, ctrl) {
            let effect = self.shell.handle_key(key);
            self.carry_out(effect);
            return;
        }
        if ctrl || alt {
            return;
        }
        if let Some(text) = &event.text {
            if !text.is_empty() && !text.chars().all(|c| c.is_control()) {
                let effect = self.shell.handle_text(text);
                self.carry_out(effect);
            }
        }
    }
}

/// Named keys the surface understands. Characters arrive through `event.text`,
/// which is also where an IME commit lands, so one path handles all typing.
fn shell_key(event: &KeyEvent, ctrl: bool) -> Option<Key> {
    let key = match &event.logical_key {
        WinitKey::Named(NamedKey::Escape) => Key::Escape,
        WinitKey::Named(NamedKey::Enter) => Key::Enter,
        WinitKey::Named(NamedKey::ArrowUp) => Key::Up,
        WinitKey::Named(NamedKey::ArrowDown) => Key::Down,
        WinitKey::Named(NamedKey::PageUp) => Key::PageUp,
        WinitKey::Named(NamedKey::PageDown) => Key::PageDown,
        WinitKey::Named(NamedKey::ArrowLeft) if ctrl => Key::WordLeft,
        WinitKey::Named(NamedKey::ArrowRight) if ctrl => Key::WordRight,
        WinitKey::Named(NamedKey::ArrowLeft) => Key::Left,
        WinitKey::Named(NamedKey::ArrowRight) => Key::Right,
        WinitKey::Named(NamedKey::Home) => Key::Home,
        WinitKey::Named(NamedKey::End) => Key::End,
        WinitKey::Named(NamedKey::Backspace) if ctrl => Key::DeleteWord,
        WinitKey::Named(NamedKey::Backspace) => Key::Backspace,
        WinitKey::Named(NamedKey::Delete) => Key::Delete,
        _ => return None,
    };
    Some(key)
}

/// Windows-only window wiring, with no-op fallbacks so the crate builds anywhere.
pub(crate) mod platform {
    use super::*;

    #[cfg(windows)]
    mod imp {
        use super::*;
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        fn handle(window: &Window) -> isize {
            match window.window_handle().map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
                _ => 0,
            }
        }

        pub fn prepare(window: &Window) {
            aether_platform::set_dpi_awareness();
            aether_platform::apply_overlay_styles(handle(window));
            aether_platform::exclude_from_capture(handle(window));
            aether_platform::set_click_through(handle(window), true);
        }

        /// The desktop windows take clicks and must appear in screenshots, so
        /// they get the styles without the capture exclusion or click-through.
        pub fn prepare_desktop(window: &Window) {
            aether_platform::set_dpi_awareness();
            aether_platform::apply_overlay_styles(handle(window));
        }

        pub fn scale(window: &Window) -> f32 {
            aether_platform::scale_for_window(handle(window))
        }

        pub fn work_area(window: &Window) -> Option<aether_platform::WorkArea> {
            aether_platform::work_area_under_cursor()
                .or_else(|| aether_platform::work_area_for_window(handle(window)))
        }

        pub fn set_click_through(window: &Window, enabled: bool) {
            aether_platform::set_click_through(handle(window), enabled);
        }

        pub fn capture_under_cursor() -> Option<aether_platform::capture::MonitorCapture> {
            match aether_platform::capture::MonitorCapture::for_monitor_under_cursor() {
                Ok(capture) => Some(capture),
                Err(e) => {
                    eprintln!("aether: desktop capture unavailable: {e}");
                    None
                }
            }
        }
    }

    #[cfg(not(windows))]
    mod imp {
        use super::*;

        pub fn prepare(_window: &Window) {}
        pub fn prepare_desktop(_window: &Window) {}
        pub fn scale(window: &Window) -> f32 {
            window.scale_factor() as f32
        }
        pub fn work_area(window: &Window) -> Option<aether_platform::WorkArea> {
            let _ = window;
            None
        }
        pub fn set_click_through(_window: &Window, _enabled: bool) {}
        pub fn capture_under_cursor() -> Option<aether_platform::capture::MonitorCapture> {
            None
        }
    }

    pub use imp::*;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_geometry_uses_the_dpi_scale() {
        let mut handler = Handler {
            requests: 0,
            ..Handler::new(
                Store::open(
                    &Paths::portable(std::env::temp_dir().join("aether-window-test"))
                        .database_file(),
                )
                .unwrap(),
                Config::default(),
                Options {
                    data_dir: None,
                    material: None,
                    hotkey: Hotkey::ALT_SPACE,
                    smoke: None,
                },
            )
        };
        handler.size = PhysicalSize::new(1020, 558);
        handler.scale = 1.5;
        let layout = handler.layout();
        assert!((layout.row_height - 84.0).abs() < 0.01);
        assert!(layout.rows_visible >= 2);
    }
}
