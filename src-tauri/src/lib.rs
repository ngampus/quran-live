//! Quran Live desktop shell (Tauri 2).
//!
//! The UI is static HTML (../ui, no build step). All streaming logic lives
//! in the `quran-live` core crate; this shell only wires config, the
//! stream key (Windows Credential Manager via `keyring`), a tray icon,
//! and start/stop/status commands to the supervisor thread.

use quran_live::supervisor::{load_state, run_supervisor, StreamState, SupervisorConfig};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{Manager, State};

const KEYRING_SERVICE: &str = "quran-live";
const KEYRING_USER: &str = "youtube-rtmp-url";

struct AppState {
    workdir: PathBuf,
    running: Mutex<bool>,
}

fn config_path(workdir: &Path) -> PathBuf {
    workdir.join("config.json")
}

/// Make relative working files (state/log/stop/ass) absolute under app data,
/// so the app behaves the same no matter where it was launched from.
fn absolutize(cfg: &mut SupervisorConfig, workdir: &Path) {
    let fix = |p: &mut String| {
        let path = Path::new(&*p);
        if path.is_relative() {
            *p = workdir.join(path).to_string_lossy().to_string();
        }
    };
    fix(&mut cfg.ass_path);
    fix(&mut cfg.state_path);
    fix(&mut cfg.log_path);
    fix(&mut cfg.stop_file);
    if cfg.mode == "file" {
        fix(&mut cfg.output);
    }
}

#[tauri::command]
fn load_config(state: State<'_, AppState>) -> SupervisorConfig {
    let mut cfg: SupervisorConfig = fs::read_to_string(config_path(&state.workdir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    absolutize(&mut cfg, &state.workdir);
    cfg
}

#[tauri::command]
fn save_config(state: State<'_, AppState>, cfg: SupervisorConfig) -> Result<(), String> {
    let _ = fs::create_dir_all(&state.workdir);
    let json = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
    fs::write(config_path(&state.workdir), json).map_err(|e| e.to_string())
}

#[tauri::command]
fn has_stream_key() -> bool {
    keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)
        .and_then(|e| e.get_password())
        .is_ok()
}

/// Start the supervisor on a background thread. `stream_key` is the full
/// RTMP URL incl. key; when provided it is saved to the OS credential
/// store, otherwise the saved one is used. It is passed to FFmpeg through
/// an environment variable and never written to config or logs.
#[tauri::command]
fn start_stream(
    state: State<'_, AppState>,
    mut cfg: SupervisorConfig,
    stream_key: Option<String>,
) -> Result<(), String> {
    {
        let mut running = state.running.lock().unwrap();
        if *running {
            return Err("stream is already running".into());
        }
        *running = true;
    }
    absolutize(&mut cfg, &state.workdir);
    let _ = fs::create_dir_all(&state.workdir);
    if let Ok(json) = serde_json::to_string_pretty(&cfg) {
        let _ = fs::write(config_path(&state.workdir), json);
    }

    if cfg.mode == "rtmp" {
        let url = match stream_key.filter(|s| !s.trim().is_empty()) {
            Some(url) => {
                if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
                    let _ = entry.set_password(url.trim());
                }
                url.trim().to_string()
            }
            None => keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)
                .and_then(|e| e.get_password())
                .map_err(|_| "no stream key saved yet — paste the RTMP URL first".to_string())?,
        };
        std::env::set_var(&cfg.rtmp_env, url);
    }

    let workdir = state.workdir.clone();
    std::thread::spawn(move || {
        let _ = run_supervisor(&cfg);
        // Clear the running flag via a marker the status command can see:
        // state.json already says stopped/failed; the flag itself is reset
        // on next start attempt check below.
        let _ = fs::write(workdir.join("supervisor.done"), b"done");
    });
    Ok(())
}

#[tauri::command]
fn stop_stream(state: State<'_, AppState>) -> Result<(), String> {
    let cfg = load_config(state);
    fs::write(&cfg.stop_file, b"stop").map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn get_status(state: State<'_, AppState>) -> StreamState {
    // If the supervisor thread finished, allow starting again.
    let done = state.workdir.join("supervisor.done");
    if done.exists() {
        let _ = fs::remove_file(&done);
        if let Ok(mut running) = state.running.lock() {
            *running = false;
        }
    }
    let cfg = load_config(state);
    load_state(&cfg.state_path).unwrap_or(StreamState {
        status: "stopped".into(),
        ..Default::default()
    })
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let workdir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            let _ = fs::create_dir_all(&workdir);
            app.manage(AppState {
                workdir,
                running: Mutex::new(false),
            });

            // Tray: show window / quit. Closing the window keeps the
            // stream running in the tray (24/7 use).
            use tauri::menu::{Menu, MenuItem};
            use tauri::tray::TrayIconBuilder;
            let show = MenuItem::with_id(app, "show", "Show Quran Live", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
            let _tray = TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            load_config,
            save_config,
            has_stream_key,
            start_stream,
            stop_stream,
            get_status
        ])
        .run(tauri::generate_context!())
        .expect("error while running Quran Live");
}
