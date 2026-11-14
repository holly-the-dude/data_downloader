#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use library_usb_downloader::{
    cloning::Cloner,
    engine::{Engine, Snapshot},
    storage,
};
use std::path::PathBuf;
use tauri::{Emitter, Manager, State};

#[tauri::command]
async fn snapshot(
    known_revision: Option<u64>,
    engine: State<'_, Engine>,
    cloner: State<'_, Cloner>,
) -> Result<Snapshot, String> {
    let engine = engine.inner().clone();
    let cloner = cloner.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut state = engine.snapshot();
        state.clone = cloner.status();
        if known_revision == Some(state.catalog_revision) {
            state.catalog = None;
        }
        state
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn discover_drives() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(storage::candidates)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn select_drive(path: String, engine: State<'_, Engine>) -> Result<(), String> {
    let engine = engine.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.select_drive(PathBuf::from(path)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn choose_drive(engine: State<'_, Engine>) -> Result<bool, String> {
    let engine = engine.inner().clone();
    if engine.busy() {
        return Err("Finish or cancel transfers before changing drives.".into());
    }
    let folder = rfd::AsyncFileDialog::new()
        .set_title("Choose the Library USB root folder")
        .pick_folder()
        .await;
    if let Some(folder) = folder {
        let path = folder.path().to_path_buf();
        tauri::async_runtime::spawn_blocking(move || engine.select_drive(path))
            .await
            .map_err(|e| e.to_string())??;
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
async fn refresh_catalog(engine: State<'_, Engine>) -> Result<(), String> {
    let engine = engine.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.refresh())
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn download(ids: Vec<String>, engine: State<'_, Engine>) -> Result<(), String> {
    let engine = engine.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.download(ids))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn cancel(id: u64, engine: State<'_, Engine>) -> Result<(), String> {
    engine.cancel(id)
}

#[tauri::command]
async fn import_files(category: String, engine: State<'_, Engine>) -> Result<bool, String> {
    let engine = engine.inner().clone();
    if engine.busy() {
        return Err("Finish or cancel the current transfers first.".into());
    }
    let files = rfd::AsyncFileDialog::new()
        .set_title("Choose files to copy onto the Library USB")
        .pick_files()
        .await;
    if let Some(files) = files {
        let paths = files.iter().map(|f| f.path().to_path_buf()).collect();
        tauri::async_runtime::spawn_blocking(move || engine.import(paths, &category))
            .await
            .map_err(|e| e.to_string())??;
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
async fn import_folder(category: String, engine: State<'_, Engine>) -> Result<bool, String> {
    let engine = engine.inner().clone();
    if engine.busy() {
        return Err("Finish transfers first".into());
    }
    if let Some(folder) = rfd::AsyncFileDialog::new()
        .set_title("Choose a folder to copy onto the Library USB")
        .pick_folder()
        .await
    {
        let path = folder.path().to_path_buf();
        tauri::async_runtime::spawn_blocking(move || engine.import_folder(path, &category))
            .await
            .map_err(|e| e.to_string())??;
        Ok(true)
    } else {
        Ok(false)
    }
}
#[tauri::command]
async fn retry(id: u64, engine: State<'_, Engine>) -> Result<(), String> {
    let engine = engine.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.retry(id))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn select_routing(filename: Option<String>, engine: State<'_, Engine>) -> Result<(), String> {
    let engine = engine.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.select_routing(filename))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn clone_scan(
    engine: State<'_, Engine>,
    cloner: State<'_, Cloner>,
) -> Result<library_usb_downloader::cloning::Scan, String> {
    if engine.busy() {
        return Err("Finish transfers before scanning clone disks".into());
    }
    let cloner = cloner.inner().clone();
    tauri::async_runtime::spawn_blocking(move || cloner.scan())
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn clone_start(
    token: String,
    source: String,
    destination: String,
    confirmation: String,
    engine: State<'_, Engine>,
    cloner: State<'_, Cloner>,
) -> Result<(), String> {
    let engine = engine.inner().clone();
    let cloner = cloner.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let root = engine.begin_clone()?;
        let finished = engine.clone();
        let result = cloner.start(token, source, destination, confirmation, root, move || {
            finished.end_clone()
        });
        if result.is_err() {
            engine.end_clone();
        }
        result
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn clone_cancel(cloner: State<'_, Cloner>) {
    cloner.cancel();
}

fn main() {
    let mut args = std::env::args_os();
    args.next();
    if args
        .next()
        .is_some_and(|arg| arg == "--library-clone-helper")
    {
        let result = args
            .next()
            .ok_or("Missing clone request path".into())
            .and_then(|path| library_usb_downloader::cloning::helper(&PathBuf::from(path)));
        if let Err(error) = result {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(target_os = "windows")]
    if let Ok(exe) = std::env::current_exe() {
        if let Some(directory) = exe.parent() {
            let runtime = directory.join("WebView2Runtime");
            if runtime.join("msedgewebview2.exe").is_file() {
                std::env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", runtime);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let _ = std::env::set_current_dir(parent);
        }
    }
    tauri::Builder::default()
        .manage(Engine::default())
        .manage(Cloner::default())
        .setup(|app| {
            let engine = app.state::<Engine>().inner().clone();
            std::thread::spawn(move || loop {
                engine.connectivity();
                std::thread::sleep(std::time::Duration::from_secs(30));
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            snapshot,
            discover_drives,
            select_drive,
            choose_drive,
            refresh_catalog,
            download,
            cancel,
            import_files,
            import_folder,
            retry,
            select_routing,
            clone_scan,
            clone_start,
            clone_cancel
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.state::<Engine>().busy() {
                    api.prevent_close();
                    let _ = window.emit("close-blocked", ());
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("Could not start Library USB Downloader");
}
