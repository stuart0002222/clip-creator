// Clip Creator: browse recordings, cut clips losslessly, rename, upload to Immich.
// No console window in the finished app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod app;
mod bgprep;
mod checker;
mod editor;
mod export;
mod extras;
mod games;
mod hdrfix;
mod immich;
mod library;
mod media;
mod moments;
mod naming;
mod platform;
mod queue;
mod said;
mod server;
mod settings;
mod shelf;
mod speakers;
mod store;
mod suggest;
mod tools;
mod tracks;
mod transcribe;
mod transcriptdb;
mod util;
mod voices;
mod voicetest;
mod whisper;

use std::sync::OnceLock;

use std::time::{Duration, Instant};

use tauri::{Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::app::{lock, st};

static HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();

/// The app window (for file dialogs that should open on top of it).
pub fn main_window() -> Option<WebviewWindow> {
    HANDLE.get().and_then(|h| h.get_webview_window("main"))
}

/// A recording passed on the command line (dropped onto the exe, or "Open with").
fn file_arg(args: &[String]) -> Option<String> {
    args.iter()
        .skip(1)
        .find(|a| !a.starts_with('-') && std::path::Path::new(a).is_file())
        .cloned()
}

/// Everything that runs in the background for the whole session.
fn start_background() {
    editor::clear_work_dir();
    settings::update_creds();
    queue::load();
    shelf::load();
    said::load();
    transcribe::load();
    app::spawn_named("thumbnails", library::thumb_worker);
    app::spawn_named("export lane", queue::export_lane);
    app::spawn_named("upload lane", queue::upload_lane);
    app::spawn_named("queue saver", queue::saver);
    app::spawn_named("transcript lane", transcribe::lane);
    app::spawn_named("second opinion lane", transcribe::second_lane);
    app::spawn_named("voices lane", transcribe::voices_lane);
    app::spawn_named("folder to transcribe", transcribe::on_open);
    app::spawn_named("old transcripts", shelf::keep_tidy);
    app::spawn_named("transcript server", transcriptdb::sync_worker);
    app::spawn_named("background prep", bgprep::worker);
}

/// Closing the window closes the app. Whatever is still in the queue carries on next time.
fn shutdown() {
    use std::sync::atomic::Ordering;
    if app::shutdown_flag().swap(true, Ordering::SeqCst) {
        return;
    }
    st().stop.store(true, Ordering::SeqCst);
    whisper::cancel_install();
    voices::stop_download();
    // stop whatever is running; interrupted items go back to waiting
    for (j, f) in queue::snapshot() {
        f.cancel.store(true, Ordering::SeqCst);
        f.upload_cancel.store(true, Ordering::SeqCst);
        let mut g = lock(&j);
        if let Some(pid) = g.pid.take() {
            tools::kill_pid(pid);
        }
        if let Some(p) = &g.prep {
            let mut pg = lock(p);
            pg.canceled = true;
            if let Some(pid) = pg.pid.take() {
                tools::kill_pid(pid);
            }
        }
    }
    extras::stop_extras();
    {
        let mut e = lock(&st().ed);
        editor::stop_editor_prep(&mut e);
    }
    tools::kill_all_children();
    st().thumbs_cv.notify_all();
    // give the export and upload lanes a moment to finish up
    let deadline = Instant::now() + Duration::from_secs(6);
    let handles: Vec<_> = std::mem::take(&mut *lock(&st().threads));
    for h in handles {
        while !h.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    for (j, _) in queue::snapshot() {
        let mut g = lock(&j);
        if g.state == "working" {
            g.state = "queued".into();
            g.progress = 0.0;
            g.phase.clear();
        }
        if g.upload_state == "uploading" {
            g.upload_state = "queued".into();
        }
    }
    queue::save();
    transcribe::save();
    tools::kill_all_children();
    std::thread::sleep(Duration::from_millis(300));
    editor::clear_work_dir();
}

fn main() {
    // Do this first, before any ffmpeg/ffprobe/Whisper child is started.
    platform::keep_children_in_job();
    let args: Vec<String> = std::env::args().collect();
    *lock(&st().pending_open) = file_arg(&args);

    // Test mode without a window: "clip-creator --server" prints the address and keeps serving.
    if args.iter().any(|a| a == "--server") {
        start_background();
        let ports = server::start().expect("server");
        println!("{}", server::open_url(ports.main));
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }

    let ports = match server::start() {
        Ok(p) => p,
        Err(e) => {
            rfd::MessageDialog::new()
                .set_title("Clip Creator")
                .set_description(format!("Clip Creator couldn't start its local server: {e}"))
                .show();
            return;
        }
    };
    let url = server::open_url(ports.main);
    println!("{url}");

    let app = tauri::Builder::default()
        // a second launch just brings this window forward (and opens the dropped file)
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
                if let Some(f) = file_arg(&argv) {
                    let _ = w.eval(format!(
                        "openFile({})",
                        serde_json::to_string(&f).unwrap_or_default()
                    ));
                }
            }
        }))
        // remembers the window's size and position
        .plugin(tauri_plugin_window_state::Builder::default().build())
        // files or folders dragged onto the window: the window shows a hint while dragging,
        // then decides what to do with them (open one, or show a folder in the library)
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::DragDrop(ev) = event {
                let Some(w) = window.app_handle().get_webview_window("main") else {
                    return;
                };
                let js = match ev {
                    tauri::DragDropEvent::Enter { .. } => "window.dropHint&&dropHint(true)".to_string(),
                    tauri::DragDropEvent::Leave => "window.dropHint&&dropHint(false)".to_string(),
                    tauri::DragDropEvent::Drop { paths, .. } => {
                        let list: Vec<serde_json::Value> = paths
                            .iter()
                            .map(|p| {
                                serde_json::json!({ "path": p.display().to_string(), "dir": p.is_dir() })
                            })
                            .collect();
                        format!(
                            "window.onDropPaths&&onDropPaths({})",
                            serde_json::Value::Array(list)
                        )
                    }
                    _ => return,
                };
                let _ = w.eval(js);
            }
        })
        .setup(move |a| {
            let _ = HANDLE.set(a.handle().clone());
            start_background();
            let parsed: tauri::Url = url.parse().expect("url");
            WebviewWindowBuilder::new(a, "main", WebviewUrl::External(parsed))
                .title("Clip Creator")
                .inner_size(1600.0, 1000.0)
                .min_inner_size(900.0, 600.0)
                .theme(Some(tauri::Theme::Dark))
                // the app's own background (--bg in app.css), so the window never flashes
                // white while the page loads
                .background_color(tauri::window::Color(13, 13, 17, 255))
                .center()
                // starts hidden: the window-state plugin first moves and resizes it to where
                // it was last time, then shows it, so it never jumps or resizes on screen
                .visible(false)
                .build()?;
            // The plugin does that in a task queued on the main thread when the window was
            // built. This one runs after it: if the plugin left the window hidden (it was saved
            // hidden), show it anyway.
            let h = a.handle().clone();
            let _ = a.run_on_main_thread(move || {
                if let Some(w) = h.get_webview_window("main") {
                    if !w.is_visible().unwrap_or(true) {
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while starting Clip Creator");

    app.run(|_handle, event| {
        if let tauri::RunEvent::Exit = event {
            shutdown();
        }
    });
}
