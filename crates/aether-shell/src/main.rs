// Release builds on Windows are a GUI app: no console window flashes behind the
// panel. Debug builds keep the console so headless modes can print their results.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! AETHER OS entry point.
//!
//! Phase 1 ships the summonable glass core: it opens the real store, indexes real
//! folders, answers real queries and renders the glass surface. Phase 2 adds the
//! interactive window (`--window`, and the default when no mode is given): a
//! borderless glass panel summoned with a global hotkey. The headless modes stay,
//! so CI can index, query and render a snapshot without a display.

use aether_core::diagnostics::{self, Diagnostics, Level};
use aether_core::{Config, Paths, Store};
use aether_glass::{material_for, MaterialId};
use aether_indexer::{scan::Cancellation, Indexer};
use aether_launcher::{respond, Outcome};
use aether_platform::DesktopHost;
use aether_renderer::{snapshot_with_ui, BackendPolicy, SurfaceFace};
use aether_ui::Shell;
use std::path::PathBuf;

mod ambient;
mod desktop;
mod window;
use std::process::ExitCode;

struct Args {
    data_dir: Option<PathBuf>,
    snapshot: Option<PathBuf>,
    index: Vec<PathBuf>,
    query: Option<String>,
    material: Option<String>,
    width: u32,
    height: u32,
    surface: Option<String>,
    pins: Vec<PathBuf>,
    activate_first: bool,
    interactive: bool,
    smoke: Option<PathBuf>,
}

fn parse_args(mut iter: impl Iterator<Item = String>) -> Result<Option<Args>, String> {
    let mut args = Args {
        data_dir: None,
        snapshot: None,
        index: Vec::new(),
        query: None,
        material: None,
        width: 1280,
        height: 800,
        surface: None,
        pins: Vec::new(),
        activate_first: false,
        interactive: false,
        smoke: None,
    };
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--snapshot" => {
                args.snapshot = Some(PathBuf::from(iter.next().ok_or("--snapshot needs a path")?))
            }
            "--index" => args.index.push(PathBuf::from(
                iter.next().ok_or("--index needs a directory")?,
            )),
            "--query" => {
                args.query = Some(iter.next().ok_or("--query needs text")?);
            }
            "--material" => args.material = Some(iter.next().ok_or("--material needs an id")?),
            "--data" => {
                args.data_dir = Some(PathBuf::from(iter.next().ok_or("--data needs a path")?))
            }
            "--width" => {
                args.width = iter
                    .next()
                    .ok_or("--width needs a number")?
                    .parse()
                    .map_err(|_| "--width must be a number")?
            }
            "--height" => {
                args.height = iter
                    .next()
                    .ok_or("--height needs a number")?
                    .parse()
                    .map_err(|_| "--height must be a number")?
            }
            "--activate" => args.activate_first = true,
            "--surface" => {
                const SURFACES: &[&str] = &[
                    "dock", "notch", "widgets", "all", "tasks", "snap", "settings",
                ];
                let name = iter
                    .next()
                    .ok_or_else(|| format!("--surface needs one of: {}", SURFACES.join(", ")))?;
                if !SURFACES.contains(&name.as_str()) {
                    return Err(format!(
                        "unknown --surface {name:?}; expected one of: {}",
                        SURFACES.join(", ")
                    ));
                }
                args.surface = Some(name);
            }
            "--pin" => args.pins.push(PathBuf::from(
                iter.next().ok_or("--pin needs an executable path")?,
            )),
            "--window" => args.interactive = true,
            "--smoke" => {
                args.smoke = Some(PathBuf::from(iter.next().ok_or("--smoke needs a path")?));
                args.interactive = true;
            }
            "--help" | "-h" => return Ok(None),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(Some(args))
}

/// Builds the dock from real data: installed apps as pins, live windows as
/// running state. On platforms without window enumeration it shows pins only.
fn build_dock(store: &Store, pins: &[PathBuf]) -> aether_dock::DockModel {
    let mut dock = aether_dock::DockModel {
        auto_hide: false,
        ..Default::default()
    };
    let mut pinned: Vec<(String, String)> = Vec::new();
    for path in pins {
        let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().to_string()) else {
            continue;
        };
        pinned.push((stem.clone(), stem));
    }
    if let Ok(favs) = store.favorites("app") {
        for reference in favs {
            let name = std::path::Path::new(&reference)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| reference.clone());
            pinned.push((reference, name));
        }
    }
    if let Ok(apps) = store.apps() {
        for app in apps.iter().take(8) {
            let app_id = std::path::Path::new(&app.path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| app.name.clone());
            if !pinned.iter().any(|(id, _)| id == &app_id) {
                pinned.push((app_id, app.name.clone()));
            }
        }
    }
    for (app_id, name) in pinned.into_iter().take(8) {
        dock.items
            .push(aether_dock::DockItem::new(&app_id, &name, true));
    }
    let windows = aether_platform::windows_now::list_windows();
    let focused = aether_platform::windows_now::focused_window().map(|f| f.window);
    dock.sync_running(&windows, focused);
    dock.show_spring.value = 1.0;
    dock.show_spring.target = 1.0;
    dock
}

/// The notch shows a real activity when this run indexed something; otherwise
/// it stays minimal rather than inventing media.
fn build_notch(indexed: Option<usize>) -> aether_notch::Notch {
    let mut notch = aether_notch::Notch::default();
    if let Some(count) = indexed {
        notch.set_activities(vec![aether_notch::Activity {
            id: "index".into(),
            kind: aether_notch::ActivityKind::Sync,
            title: format!("{count} files indexed"),
            subtitle: "Library index".into(),
            progress: Some(1.0),
            controllable: false,
        }]);
    }
    notch
}

fn usage() -> &'static str {
    "AETHER OS — liquid glass desktop suite

Usage:
  aether-shell                                  open the interactive window (Alt+Space toggles)
  aether-shell --window                         same, explicitly
  aether-shell --snapshot <file.png>            render the glass surface
      [--material aero_glass] [--width 1280] [--height 800]
  aether-shell --index <dir> [--index <dir>]    index real folders
  aether-shell --query <text>                   run one launcher query
  aether-shell --surface <what> --snapshot f    render the ambient layer
      dock | notch | widgets | all | tasks | snap | settings
  aether-shell --data <dir>                     use a portable profile

Options:
  --activate   open the first result through the desktop host
  --window     run the interactive glass window (default with no other mode)
  --smoke <f>  open the window, present one frame, write <f>, exit
  -h, --help   show this help"
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(Some(args)) => args,
        Ok(None) => {
            println!("{}", usage());
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("aether-shell: {message}\n\n{}", usage());
            return ExitCode::from(2);
        }
    };

    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            diagnostics::log(Level::Error, format!("run failed: {message}"));
            eprintln!("aether-shell: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), String> {
    #[cfg(windows)]
    {
        aether_platform::set_dpi_awareness();
    }

    let paths = match &args.data_dir {
        Some(root) => Paths::portable(root),
        None => Paths::resolve(),
    };
    // The log lives beside the profile so a GUI build (no console) still leaves
    // evidence of what happened. A failure to open it must not stop the shell.
    match Diagnostics::open(&paths.data_dir) {
        Ok(diagnostics) => {
            let log_path = diagnostics.path().display().to_string();
            diagnostics::install(diagnostics);
            diagnostics::install_panic_hook();
            diagnostics::log(
                Level::Info,
                format!(
                    "aether-shell {} starting · profile {} · log {}",
                    env!("CARGO_PKG_VERSION"),
                    paths.data_dir.display(),
                    log_path
                ),
            );
        }
        Err(e) => eprintln!("aether-shell: diagnostics log unavailable: {e}"),
    }
    let config = Config::load_or_create(&paths).map_err(|e| e.to_string())?;
    config.validate().map_err(|e| e.to_string())?;
    let store = Store::open(&paths.database_file()).map_err(|e| e.to_string())?;

    println!("AETHER OS · profile {}", paths.data_dir.display());
    println!(
        "material {} · indexed files {}",
        config.appearance.material,
        store.file_count().map_err(|e| e.to_string())?
    );

    let mut indexed_entries: Option<usize> = None;
    if !args.index.is_empty() {
        let mut indexer = Indexer::from_config(&config.indexing);
        indexer.roots = args.index.clone();
        let stats = indexer
            .run(&store, &Cancellation::new(), &mut |_| {})
            .map_err(|e| e.to_string())?;
        indexed_entries = Some(stats.indexed);
        println!(
            "indexed {} entries ({} scanned, {} skipped, {} ms{} )",
            stats.indexed,
            stats.scanned,
            stats.skipped,
            stats.elapsed_ms,
            if stats.truncated { ", truncated" } else { "" }
        );
    }

    if let Some(query) = &args.query {
        let response = respond(&store, &config.launcher, query).map_err(|e| e.to_string())?;
        match &response.outcome {
            Outcome::Empty => println!("(empty query)"),
            Outcome::Math {
                expression,
                display,
            } => {
                println!("{expression} = {display}")
            }
            Outcome::Convert { input, display } => println!("{input} = {display}"),
            Outcome::Command {
                command,
                requires_confirmation,
            } => println!(
                "command: {} (confirmation: {})",
                command.title(),
                if *requires_confirmation {
                    "required"
                } else {
                    "not needed"
                }
            ),
            Outcome::Alias { alias, target } => println!("alias {alias} -> {target}"),
            Outcome::Invalid { message } => println!("invalid: {message}"),
            Outcome::Search { hits } => {
                if hits.is_empty() {
                    println!("no results for {query:?}");
                }
                for (i, hit) in hits.iter().enumerate() {
                    println!(
                        "{:>2}. [{}] {} — {} ({:.0})",
                        i + 1,
                        hit.kind.as_str(),
                        hit.title,
                        hit.subtitle,
                        hit.score
                    );
                }
                if args.activate_first {
                    if let Some(hit) = hits.first() {
                        let host = DesktopHost;
                        aether_launcher::activate(&store, &host, query, hit)
                            .map_err(|e| format!("activate failed: {e}"))?;
                        println!("activated {}", hit.path);
                    }
                }
            }
        }
        println!(
            "actions: {:?}",
            response
                .actions
                .iter()
                .map(|a| a.label())
                .collect::<Vec<_>>()
        );
    }

    if let (Some(what), Some(path)) = (&args.surface, &args.snapshot) {
        let frame = aether_glass::reference::Frame::window(args.width, args.height);
        let tokens = aether_core::Tokens::default();
        let face = SurfaceFace::system(&tokens);
        let want = |name: &str| what == "all" || what == name;

        if matches!(what.as_str(), "tasks" | "snap" | "settings") {
            let manager = (what == "tasks").then(|| {
                let mut manager = aether_processes::TaskManager::new(60, std::process::id());
                manager.update(aether_platform::process_list::snapshot(std::process::id()));
                std::thread::sleep(std::time::Duration::from_millis(260));
                manager.update(aether_platform::process_list::snapshot(std::process::id()));
                manager
            });
            let preview = aether_settings::Preview::from_config(&config);
            let profiles = aether_settings::Profiles::default();
            let names = profiles.names();
            let snap = aether_renderer::snapshot_system(
                &frame,
                what,
                manager.as_ref(),
                Some(&preview),
                &names,
                Some(profiles.active()),
                face.as_ref(),
                &tokens,
                path,
            )
            .map_err(|e| e.to_string())?;
            println!(
                "surface {what} {}×{} · {} · {} bytes · {}",
                snap.width,
                snap.height,
                snap.backend.as_str(),
                snap.bytes,
                snap.path.display()
            );
            return Ok(());
        }

        let dock = want("dock").then(|| build_dock(&store, &args.pins));
        let notch = want("notch").then(|| build_notch(indexed_entries));
        let engine = want("widgets").then(|| {
            let mut engine = aether_widgets::Engine::from_ids(
                &[
                    "cpu",
                    "memory",
                    "uptime",
                    "processes",
                    "download",
                    "battery",
                ],
                200,
            );
            // Two samples a moment apart: CPU and network are deltas, so a single
            // read would honestly report zero.
            engine.poll(1);
            std::thread::sleep(std::time::Duration::from_millis(260));
            engine.poll(300);
            engine
        });

        let snap = aether_renderer::snapshot_ambient(
            &frame,
            dock.as_ref(),
            notch.as_ref(),
            engine.as_ref(),
            face.as_ref(),
            &tokens,
            path,
        )
        .map_err(|e| e.to_string())?;
        println!(
            "surface {what} {}×{} · {} · {} bytes · {}",
            snap.width,
            snap.height,
            snap.backend.as_str(),
            snap.bytes,
            snap.path.display()
        );
        if let Some(note) = &snap.note {
            println!("note: {note}");
        }
        return Ok(());
    }

    if let Some(path) = &args.snapshot {
        let id = args
            .material
            .clone()
            .unwrap_or_else(|| config.appearance.material.clone());
        let (material, known) = material_for(&id);
        if !known {
            eprintln!(
                "aether-shell: unknown material {id:?}, using {}",
                MaterialId::LiquidGlass.id()
            );
        }
        let frame = aether_renderer::launcher_frame(args.width, args.height);
        let tokens = aether_core::Tokens::default();
        let face = SurfaceFace::system(&tokens);
        let mut shell = Shell::new(6);
        if let Some(query) = &args.query {
            shell.set_query(query);
            let response = respond(&store, &config.launcher, query).map_err(|e| e.to_string())?;
            shell.apply(&response);
        }
        let snap = snapshot_with_ui(
            &frame,
            &shell.frame(),
            face.as_ref(),
            material,
            &tokens,
            path,
            BackendPolicy::Auto,
        )
        .map_err(|e| e.to_string())?;
        if let Some(face) = &face {
            println!("type: {}", face.name());
        } else {
            eprintln!("aether-shell: no system font found, snapshot has no text");
        }
        println!(
            "surface {}×{} · {} · {} bytes · {}",
            snap.width,
            snap.height,
            snap.backend.as_str(),
            snap.bytes,
            snap.path.display()
        );
        if let Some(note) = &snap.note {
            println!("note: {note}");
        }
    }

    if args.interactive
        || (args.snapshot.is_none() && args.query.is_none() && args.index.is_empty())
    {
        let hotkey = match aether_platform::input::Hotkey::parse(&config.general.hotkey) {
            Ok(hotkey) => hotkey,
            Err(e) => {
                diagnostics::log(
                    Level::Warn,
                    format!(
                        "hotkey {:?} is invalid ({e}), falling back to Alt+Space",
                        config.general.hotkey
                    ),
                );
                eprintln!(
                    "aether-shell: hotkey {:?} is invalid ({e}), using Alt+Space",
                    config.general.hotkey
                );
                aether_platform::input::Hotkey::ALT_SPACE
            }
        };
        diagnostics::log(
            Level::Info,
            format!(
                "window mode · material {} · hotkey {} · tray on",
                config.appearance.material, config.general.hotkey
            ),
        );
        println!("aether: store {}", paths.database_file().display());
        return window::run(window::Options {
            data_dir: args.data_dir.clone(),
            material: args.material.clone(),
            hotkey,
            smoke: args.smoke.clone(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_args;

    #[test]
    fn rejects_unknown_surface_before_taking_a_snapshot() {
        let args = ["--snapshot", "out.png", "--surface", "dokk"];
        let Err(error) = parse_args(args.into_iter().map(String::from)) else {
            panic!("unknown surface was accepted");
        };
        assert!(error.contains("--surface") && error.contains("dokk"));
    }

    #[test]
    fn accepts_all_snapshot_surfaces() {
        for name in [
            "dock", "notch", "widgets", "all", "tasks", "snap", "settings",
        ] {
            let args = ["--surface", name, "--snapshot", "out.png"];
            let parsed = parse_args(args.into_iter().map(String::from))
                .unwrap()
                .unwrap();
            assert_eq!(parsed.surface.as_deref(), Some(name));
        }
    }
}
