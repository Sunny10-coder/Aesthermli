//! The desktop windows: a dock strip along the bottom of the work area and the
//! notch card at the top centre.
//!
//! These are real always-on-top windows, separate from the launcher panel. Each
//! one paints the [`crate::ambient`] model and forwards pointer input back to it,
//! so a click acts on the tile the user pointed at: dock tiles raise, minimise or
//! launch the applications behind them, the notch pill expands or collapses the
//! card, and the card's rows navigate files, end a process or change material.

use crate::ambient::{self, Ambient, CardHit, Plan};
use crate::window::platform;
use aether_core::diagnostics::{self, Level};
use aether_core::Tokens;
use aether_glass::reference::Frame;
use aether_glass::MaterialId;
use aether_renderer::paint::{Canvas, Rect};
use aether_renderer::surface::{Backdrop, Presenter};
use aether_renderer::SurfaceFace;
use std::sync::Arc;
use std::time::Instant;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId, WindowLevel};

struct Surface {
    window: Arc<Window>,
    presenter: Option<Presenter>,
    size: PhysicalSize<u32>,
    framed: bool,
    /// The GPU surface is dead and this window paints through GDI instead.
    software: bool,
    /// `desktop.dock` / `desktop.notch`: a disabled surface is never drawn or gated on.
    enabled: bool,
    failures: u32,
    reported: Option<String>,
    refused: bool,
}

/// Frame failures in a row before the GPU surface is dropped for GDI.
const FALLBACK_AFTER: u32 = 2;

impl Surface {
    fn new(window: Arc<Window>, enabled: bool) -> Surface {
        let size = window.inner_size();
        Surface {
            window,
            presenter: None,
            size,
            framed: false,
            software: false,
            enabled,
            failures: 0,
            reported: None,
            refused: false,
        }
    }

    fn ensure_presenter(&mut self) -> bool {
        if self.presenter.is_some() || self.software {
            return true;
        }
        match Presenter::new(
            self.window.clone(),
            self.size.width.max(1),
            self.size.height.max(1),
        ) {
            Ok(presenter) => {
                self.presenter = Some(presenter);
                true
            }
            Err(e) => {
                diagnostics::log(Level::Warn, format!("desktop surface unavailable: {e}"));
                eprintln!("aether: desktop surface unavailable: {e}");
                self.reported = Some(e.clone());
                self.use_software(&e);
                self.software
            }
        }
    }

    fn render_failed(&mut self, error: String) {
        self.failures += 1;
        if self.reported.as_deref() != Some(error.as_str()) {
            diagnostics::log(Level::Warn, format!("desktop GPU frame failed: {error}"));
            eprintln!("aether: desktop frame failed: {error}");
            self.reported = Some(error.clone());
        }
        if self.failures >= FALLBACK_AFTER {
            self.use_software(&error);
        } else {
            self.window.request_redraw();
        }
    }

    /// Drops the dead surface for GDI, so the dock and the card stay visible on
    /// a machine whose adapter accepts a device but refuses every frame.
    fn use_software(&mut self, reason: &str) {
        if self.software || !cfg!(windows) {
            return;
        }
        diagnostics::log(
            Level::Warn,
            format!("desktop surface switched to GDI: {reason}"),
        );
        self.presenter = None;
        self.software = true;
        self.refused = false;
        self.window.set_transparent(false);
        self.window.request_redraw();
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        self.size = size;
        self.framed = false;
        if let Some(presenter) = &mut self.presenter {
            presenter.resize(size.width.max(1), size.height.max(1));
        }
    }

    /// Logical size, so the layer keeps its own metrics in logical pixels.
    fn logical(&self, scale: f32) -> (u32, u32) {
        (
            (self.size.width as f32 / scale).round().max(1.0) as u32,
            (self.size.height as f32 / scale).round().max(1.0) as u32,
        )
    }
}

pub struct Desktop {
    pub ambient: Ambient,
    dock: Surface,
    card: Surface,
    face: Option<SurfaceFace>,
    scale: f32,
    material: MaterialId,
    /// Last pointer position seen in either window.
    pub cursor: PhysicalPosition<f64>,
    last_tick: Instant,
}

impl Desktop {
    /// Creates both windows. Returns `None` when the event loop will not take
    /// another window; the launcher keeps working on its own in that case.
    pub fn create(
        event_loop: &ActiveEventLoop,
        tokens: Tokens,
        material: MaterialId,
        settings: &aether_core::config::Desktop,
    ) -> Option<Desktop> {
        let mut ambient = Ambient::new();
        ambient.tokens = tokens;
        ambient.refresh_windows();

        let dock_attributes = Window::default_attributes()
            .with_title("AETHER Dock")
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(PhysicalSize::new(1280, ambient::DOCK_HEIGHT as u32));
        let dock = event_loop.create_window(dock_attributes).ok()?;
        platform::prepare_desktop(&dock);
        let scale = platform::scale(&dock);

        // The work area decides where the strip sits: above the taskbar, or
        // along the top edge when `desktop.dock_edge = "top"`.
        let top_edge = settings.dock_edge == "top";
        let (width, height) = match platform::work_area(&dock) {
            Some(work) => {
                let dock_height = (ambient::DOCK_HEIGHT * scale).round() as i32;
                dock.set_outer_position(PhysicalPosition::new(
                    work.x,
                    if top_edge {
                        work.y
                    } else {
                        work.y + work.height - dock_height
                    },
                ));
                let _ = dock
                    .request_inner_size(PhysicalSize::new(work.width as u32, dock_height as u32));
                (
                    work.width,
                    work.centred_x((ambient.card_size().0 * scale) as i32),
                )
            }
            None => (1280, 0),
        };
        let _ = width;

        let (card_w, card_h) = ambient.card_size();
        let card_attributes = Window::default_attributes()
            .with_title("AETHER Notch")
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(PhysicalSize::new(
                (card_w * scale).round() as u32,
                (card_h * scale).round() as u32,
            ))
            .with_position(PhysicalPosition::new(height, 24));
        let card = event_loop.create_window(card_attributes).ok()?;
        platform::prepare_desktop(&card);

        let face = SurfaceFace::system(&ambient.tokens);
        // A disabled surface keeps its window (layout and hit-testing stay simple)
        // but never shows, never draws and is not part of the first-frame gate.
        if !settings.dock {
            dock.set_visible(false);
        }
        if !settings.notch {
            card.set_visible(false);
        }
        Some(Desktop {
            ambient,
            dock: Surface::new(Arc::new(dock), settings.dock),
            card: Surface::new(Arc::new(card), settings.notch),
            face,
            scale,
            material,
            cursor: PhysicalPosition::new(0.0, 0.0),
            last_tick: Instant::now(),
        })
    }

    pub fn contains(&self, id: WindowId) -> bool {
        self.dock.window.id() == id || self.card.window.id() == id
    }

    pub fn dock_window(&self) -> &Window {
        &self.dock.window
    }

    pub fn card_window(&self) -> &Window {
        &self.card.window
    }

    pub fn resize(&mut self, id: WindowId, size: PhysicalSize<u32>) {
        if self.dock.window.id() == id {
            self.dock.resize(size);
            self.dock.window.request_redraw();
        } else if self.card.window.id() == id {
            self.card.resize(size);
            self.card.window.request_redraw();
        }
    }

    /// Re-reads live sources once a second and repaints when they moved.
    pub fn tick(&mut self) {
        if self.last_tick.elapsed() < std::time::Duration::from_millis(250) {
            return;
        }
        self.last_tick = Instant::now();
        if self.ambient.tick(Instant::now()) {
            self.dock.window.request_redraw();
            self.card.window.request_redraw();
        }
    }

    /// True once every enabled window has presented a frame.
    pub fn framed(&self) -> bool {
        (self.dock.framed || !self.dock.enabled) && (self.card.framed || !self.card.enabled)
    }

    /// Which presenter each window ended up on, for the smoke report.
    pub fn describe(&self) -> String {
        let mode = |surface: &Surface| {
            if !surface.enabled {
                "off"
            } else if surface.software {
                "gdi"
            } else if surface.presenter.is_some() {
                "gpu"
            } else {
                "none"
            }
        };
        format!("dock={} notch={}", mode(&self.dock), mode(&self.card))
    }

    /// The last surface error seen, if any, for the smoke report.
    pub fn last_error(&self) -> Option<String> {
        self.dock
            .reported
            .clone()
            .or_else(|| self.card.reported.clone())
    }

    /// Paints and presents one of the windows.
    pub fn redraw(&mut self, id: WindowId, material: MaterialId) {
        self.material = material;
        if self.dock.window.id() == id {
            if !self.dock.enabled || !self.dock.ensure_presenter() {
                return;
            }
            self.ambient.refresh_windows();
            let (width, height) = self.dock.logical(self.scale);
            let mut rgba = vec![0u8; (width * height * 4) as usize];
            let faces = self.face.as_ref().map(|face| &face.faces);
            {
                let mut canvas = Canvas::new(width, height, &mut rgba);
                self.ambient.paint_dock(
                    &mut canvas,
                    Rect::new(0.0, 0.0, width as f32, height as f32),
                    faces,
                );
            }
            present(
                &mut self.dock,
                rgba,
                width,
                height,
                self.material,
                &self.ambient.tokens,
            );
            return;
        }
        if self.card.window.id() == id {
            if !self.card.enabled || !self.card.ensure_presenter() {
                return;
            }
            let (width, height) = self.card.logical(self.scale);
            let mut rgba = vec![0u8; (width * height * 4) as usize];
            let faces = self.face.as_ref().map(|face| &face.faces);
            {
                let mut canvas = Canvas::new(width, height, &mut rgba);
                self.ambient.paint_card(
                    &mut canvas,
                    Rect::new(0.0, 0.0, width as f32, height as f32),
                    faces,
                );
            }
            present(
                &mut self.card,
                rgba,
                width,
                height,
                self.material,
                &self.ambient.tokens,
            );
        }
    }

    fn resize_card(&mut self) {
        let (width, height) = self.ambient.card_size();
        let _ = self
            .card
            .window
            .request_inner_size(LogicalSize::new(width, height));
    }

    /// Pointer position inside one of the windows, in logical coordinates.
    pub fn pointer(&mut self, id: WindowId, position: PhysicalPosition<f64>) -> Option<Plan> {
        let x = position.x as f32 / self.scale;
        let y = position.y as f32 / self.scale;
        if self.dock.window.id() == id {
            for (index, tile) in self.ambient.dock_tiles().iter().enumerate() {
                if tile.contains(x, y) {
                    return Some(self.ambient.plan_dock(index));
                }
            }
            return None;
        }
        if self.card.window.id() == id {
            if self.ambient.pill().contains(x, y) {
                return Some(self.ambient.plan_card(CardHit::Pill));
            }
            for (index, tile) in self.ambient.card_rows().iter().enumerate() {
                if tile.contains(x, y) {
                    return Some(self.ambient.plan_card(CardHit::Row(index)));
                }
            }
            for (index, tile) in self.ambient.widget_tiles().iter().enumerate() {
                if tile.contains(x, y) {
                    return Some(self.ambient.plan_card(CardHit::Widget(index)));
                }
            }
        }
        None
    }

    /// Carries out a plan against the real desktop.
    pub fn apply(&mut self, plan: Plan) {
        match plan {
            Plan::Nothing => {}
            Plan::Pane(pane) => {
                self.ambient.open_pane(pane);
                self.resize_card();
            }
            Plan::ToggleCard => {
                self.ambient.toggle_card();
                self.resize_card();
            }
            Plan::Launch(target) => {
                if let Err(e) = aether_platform::launch(&target) {
                    eprintln!("aether: cannot launch {target}: {e}");
                }
            }
            Plan::Show(ids) | Plan::Restore(ids) => {
                for id in ids {
                    aether_platform::wm::set_minimized(id, false);
                    aether_platform::wm::focus(id);
                }
            }
            Plan::Minimize(ids) => {
                for id in ids {
                    aether_platform::wm::set_minimized(id, true);
                }
            }
            Plan::Open(path) => {
                if let Err(e) = aether_platform::launch(&path.to_string_lossy()) {
                    eprintln!("aether: cannot open {}: {e}", path.display());
                }
            }
            Plan::Enter(path) => self.ambient.load_directory(path),
            Plan::EndTask(pid) => {
                self.ambient.status = Some(match ambient::end_task(&mut self.ambient.tasks, pid) {
                    aether_processes::EndTask::AwaitingConfirmation(_) => {
                        "click again to end the process".to_string()
                    }
                    aether_processes::EndTask::Execute(pid) => format!("ended {pid}"),
                    aether_processes::EndTask::Cancelled => "not ended".to_string(),
                });
            }
            Plan::CycleMaterial => self.ambient.cycle_material(),
        }
        self.dock.window.request_redraw();
        self.card.window.request_redraw();
    }
}

fn present(
    surface: &mut Surface,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    material: MaterialId,
    tokens: &Tokens,
) {
    let frame = Frame::window(width, height);
    let gpu = match surface.presenter.as_mut() {
        Some(presenter) => {
            presenter.set_overlay(&rgba, width, height);
            let backdrop = Backdrop::procedural(&frame);
            presenter.set_backdrop(&backdrop);
            Some(presenter.render(&frame, material, tokens))
        }
        None => None,
    };
    match gpu {
        Some(Ok(())) => {
            surface.framed = true;
            surface.failures = 0;
            return;
        }
        Some(Err(error)) => surface.render_failed(error),
        None => {}
    }
    if !surface.software {
        return;
    }
    match aether_platform::software::present(&surface.window, width, height, &rgba) {
        Ok(()) => surface.framed = true,
        Err(e) => {
            if !surface.refused {
                surface.refused = true;
                diagnostics::log(Level::Warn, format!("desktop software present failed: {e}"));
                eprintln!("aether: desktop software present failed: {e}");
            }
        }
    }
}
