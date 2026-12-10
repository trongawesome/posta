//! Posta desktop app: a thin Tauri shell over `posta-core`.

pub mod changes;
pub mod commands;

use std::sync::Mutex;
use std::time::Duration;

use posta_core::Posta;
use tauri::async_runtime::JoinHandle;
use tauri::{Emitter, Manager, RunEvent};
use tokio::sync::watch;

/// Background work started at launch: the scheduler loop and the change
/// watcher. Both stop when `stop` is set to true.
struct Background {
    stop: watch::Sender<bool>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = posta_core::default_data_dir();
            let posta = Posta::open(&dir)
                .map_err(|e| format!("Could not open Posta's data in {}: {e}", dir.display()))?;

            // Media thumbnails load through the asset protocol; allow the
            // media folder wherever the data dir is (POSTA_DATA_DIR included).
            let media = dir.join("media");
            let media = media.canonicalize().unwrap_or(media);
            app.asset_protocol_scope().allow_directory(&media, true)?;

            let (stop, stop_rx) = watch::channel(false);

            let scheduler = {
                let posta = posta.clone();
                let mut rx = stop_rx.clone();
                tauri::async_runtime::spawn(async move {
                    let shutdown = async move {
                        let _ = rx.wait_for(|v| *v).await;
                    };
                    if let Err(e) = posta.run_scheduler(shutdown).await {
                        eprintln!("posta: scheduler stopped with an error: {e}");
                    }
                })
            };

            let watcher = {
                let posta = posta.clone();
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(changes::watch_changes(
                    posta,
                    stop_rx,
                    changes::POLL_EVERY,
                    move || {
                        let _ = handle.emit(changes::CHANGED_EVENT, ());
                    },
                ))
            };

            app.manage(posta);
            app.manage(Background {
                stop,
                tasks: Mutex::new(vec![scheduler, watcher]),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::providers,
            commands::channels,
            commands::add_channel,
            commands::remove_channel,
            commands::create_post,
            commands::update_post,
            commands::delete_post,
            commands::get_post,
            commands::list_posts,
            commands::import_media,
            commands::list_media,
            commands::delete_media,
            commands::scheduler_status,
            commands::late_posts,
            commands::resolve_late,
            commands::late_window_minutes,
            commands::set_late_window_minutes,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Posta");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            shutdown(handle);
        }
    });
}

/// Stops the scheduler and the watcher, letting sends in progress finish
/// (the scheduler waits up to 30 seconds for them).
fn shutdown(handle: &tauri::AppHandle) {
    let Some(bg) = handle.try_state::<Background>() else {
        return;
    };
    let _ = bg.stop.send(true);
    let tasks: Vec<_> = bg
        .tasks
        .lock()
        .map(|mut t| t.drain(..).collect())
        .unwrap_or_default();
    tauri::async_runtime::block_on(async move {
        let _ = tokio::time::timeout(Duration::from_secs(35), async move {
            for t in tasks {
                let _ = t.await;
            }
        })
        .await;
    });
}
