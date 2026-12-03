//! Desktop shell for the Program Mapping & Gap Analysis Tool.
//!
//! The tool itself is one HTML file (see `../tool`). This shell shows it in a window and
//! gives it the file access a browser would: native Save and folder dialogs, Auto Save into a
//! chosen folder, and the shared workfile lock for Teams folders.
//!
//! File access is limited to what the user picked. A command can only touch a path inside a
//! folder chosen in a folder dialog, or a file chosen in a Save dialog. Chosen folders are
//! remembered between sessions in `granted-folders.json` in the app's config folder.
//!
//! Paths are resolved with `dunce`, so Windows paths stay in the familiar `C:\\...` form.
//!
//! Licensing (see `license.rs`): the app runs as a 30-day trial until a product key is
//! entered. When the trial ends, every file and dialog command is refused until a key is
//! entered, and the page shows the licence screen.

pub mod license;
use license::Licensing;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde::Serialize;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;
use tauri::{Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_opener::OpenerExt;

const MAIN: &str = "main";
const CLOSE_EVENT: &str = "pm://close-requested";

// ---------------------------------------------------------------------------
// Access control
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct Grants {
    folders: Mutex<Vec<PathBuf>>,
    files: Mutex<Vec<PathBuf>>,
    store: Mutex<Option<PathBuf>>,
}

impl Grants {
    fn load(store: PathBuf) -> Self {
        let folders: Vec<PathBuf> = std::fs::read_to_string(&store)
            .ok()
            .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
            .unwrap_or_default()
            .into_iter()
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .collect();
        Grants { folders: Mutex::new(folders), files: Mutex::new(Vec::new()), store: Mutex::new(Some(store)) }
    }

    fn save(&self) {
        let store = self.store.lock().unwrap().clone();
        if let Some(store) = store {
            let list: Vec<String> = self.folders.lock().unwrap().iter().map(|p| p.to_string_lossy().into_owned()).collect();
            if let Some(dir) = store.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&store, serde_json::to_string_pretty(&list).unwrap_or_default());
        }
    }

    pub fn grant_folder(&self, p: &Path) {
        if let Ok(c) = dunce::canonicalize(p) {
            let mut f = self.folders.lock().unwrap();
            if !f.contains(&c) {
                f.push(c);
            }
            drop(f);
            self.save();
        }
    }

    pub fn grant_file(&self, p: &Path) {
        if let Some(c) = normalise(p) {
            let mut f = self.files.lock().unwrap();
            if !f.contains(&c) {
                f.push(c);
            }
        }
    }

    /// True when `p` is a granted file, or sits inside a granted folder.
    pub fn allows(&self, p: &Path) -> bool {
        let Some(c) = normalise(p) else { return false };
        if self.files.lock().unwrap().contains(&c) {
            return true;
        }
        self.folders.lock().unwrap().iter().any(|root| c.starts_with(root))
    }
}

/// Resolves a path without requiring the file to exist: the parent folder is
/// canonicalised and the file name appended. Paths with `..` are refused.
fn normalise(p: &Path) -> Option<PathBuf> {
    if !p.is_absolute() || p.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    if let Ok(c) = dunce::canonicalize(p) {
        return Some(c);
    }
    let parent = dunce::canonicalize(p.parent()?).ok()?;
    Some(parent.join(p.file_name()?))
}

fn checked(grants: &Grants, path: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(path);
    if grants.allows(&p) {
        Ok(p)
    } else {
        Err(format!("Access to {path} was not granted. Select the folder again in Program setup."))
    }
}

// ---------------------------------------------------------------------------
// File commands
// ---------------------------------------------------------------------------

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    name: String,
    path: String,
    is_dir: bool,
    size: u64,
    modified: u64,
}

fn entry(p: &Path) -> Option<Entry> {
    let m = std::fs::metadata(p).ok()?;
    let modified = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
    Some(Entry {
        name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        path: p.to_string_lossy().into_owned(),
        is_dir: m.is_dir(),
        size: m.len(),
        modified,
    })
}

/// Writes through a temporary file and a rename, so a synced folder never holds half a file.
pub fn write_atomic(p: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let tmp = p.with_file_name(format!(".{name}.pm-tmp"));
    std::fs::write(&tmp, bytes)?;
    match std::fs::rename(&tmp, p) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Some sync clients hold the target open. Fall back to a direct write.
            let r = std::fs::write(p, bytes);
            let _ = std::fs::remove_file(&tmp);
            r
        }
    }
}

#[tauri::command]
fn fs_allowed(grants: State<'_, Grants>, path: String) -> bool {
    grants.allows(Path::new(&path))
}

#[tauri::command]
fn fs_stat(grants: State<'_, Grants>, lic: State<'_, Licensing>, path: String) -> Result<Option<Entry>, String> {
    lic.ensure_open()?;
    let p = checked(&grants, &path)?;
    Ok(entry(&p))
}

#[tauri::command]
fn fs_list(grants: State<'_, Grants>, lic: State<'_, Licensing>, path: String) -> Result<Vec<Entry>, String> {
    lic.ensure_open()?;
    let p = checked(&grants, &path)?;
    let mut out: Vec<Entry> = std::fs::read_dir(&p)
        .map_err(|e| e.to_string())?
        .filter_map(|d| d.ok())
        .filter_map(|d| entry(&d.path()))
        .filter(|e| !e.name.ends_with(".pm-tmp"))
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

#[tauri::command]
fn fs_read(grants: State<'_, Grants>, lic: State<'_, Licensing>, path: String) -> Result<String, String> {
    lic.ensure_open()?;
    let p = checked(&grants, &path)?;
    std::fs::read(&p).map(|b| B64.encode(b)).map_err(|e| e.to_string())
}

#[tauri::command]
fn fs_write(grants: State<'_, Grants>, lic: State<'_, Licensing>, path: String, data: String) -> Result<Entry, String> {
    lic.ensure_open()?;
    let p = checked(&grants, &path)?;
    let bytes = B64.decode(data.as_bytes()).map_err(|e| e.to_string())?;
    write_atomic(&p, &bytes).map_err(|e| e.to_string())?;
    entry(&p).ok_or_else(|| "The file was written but could not be read back.".into())
}

#[tauri::command]
fn fs_remove(grants: State<'_, Grants>, lic: State<'_, Licensing>, path: String) -> Result<(), String> {
    lic.ensure_open()?;
    let p = checked(&grants, &path)?;
    if p.is_dir() {
        return Err("Folders are never deleted by this app.".into());
    }
    match std::fs::remove_file(&p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

// ---------------------------------------------------------------------------
// Dialogs
// ---------------------------------------------------------------------------

#[tauri::command]
async fn pick_folder(
    window: WebviewWindow,
    grants: State<'_, Grants>,
    lic: State<'_, Licensing>,
    title: Option<String>,
    start: Option<String>,
) -> Result<Option<String>, String> {
    lic.ensure_open()?;
    let mut d = window.dialog().file().set_parent(&window);
    if let Some(t) = title {
        d = d.set_title(t);
    }
    if let Some(s) = start.filter(|s| Path::new(s).is_dir()) {
        d = d.set_directory(s);
    }
    match d.blocking_pick_folder() {
        None => Ok(None),
        Some(fp) => {
            let p = fp.into_path().map_err(|e| e.to_string())?;
            grants.grant_folder(&p);
            Ok(Some(dunce::canonicalize(&p).unwrap_or(p).to_string_lossy().into_owned()))
        }
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn pick_save_file(
    window: WebviewWindow,
    grants: State<'_, Grants>,
    lic: State<'_, Licensing>,
    title: Option<String>,
    start: Option<String>,
    file_name: String,
    filter_name: Option<String>,
    extensions: Vec<String>,
) -> Result<Option<String>, String> {
    lic.ensure_open()?;
    let mut d = window.dialog().file().set_parent(&window).set_file_name(file_name);
    if let Some(t) = title {
        d = d.set_title(t);
    }
    if let Some(s) = start.filter(|s| Path::new(s).is_dir()) {
        d = d.set_directory(s);
    }
    let exts: Vec<&str> = extensions.iter().map(|e| e.trim_start_matches('.')).filter(|e| !e.is_empty()).collect();
    if !exts.is_empty() {
        d = d.add_filter(filter_name.unwrap_or_else(|| "File".into()), &exts);
    }
    match d.blocking_save_file() {
        None => Ok(None),
        Some(fp) => {
            let p = fp.into_path().map_err(|e| e.to_string())?;
            grants.grant_file(&p);
            Ok(Some(p.to_string_lossy().into_owned()))
        }
    }
}

// ---------------------------------------------------------------------------
// App commands
// ---------------------------------------------------------------------------

#[derive(Default)]
struct CloseState {
    bridge_ready: AtomicBool,
    closing: AtomicBool,
}

#[tauri::command]
fn bridge_ready(state: State<'_, CloseState>) {
    state.bridge_ready.store(true, Ordering::SeqCst);
}

/// Asks whether to close with unsaved work. Returns true to close.
#[tauri::command]
async fn confirm_discard(window: WebviewWindow) -> bool {
    window
        .dialog()
        .message("You have changes that are not saved in a workfile.\n\nClose the app and lose them? Select Cancel to go back and save.")
        .title("Unsaved changes")
        .kind(MessageDialogKind::Warning)
        .parent(&window)
        .buttons(MessageDialogButtons::OkCancelCustom("Close without saving".into(), "Cancel".into()))
        .blocking_show()
}

#[tauri::command]
fn close_app(window: WebviewWindow, state: State<'_, CloseState>) -> Result<(), String> {
    state.closing.store(true, Ordering::SeqCst);
    window.destroy().map_err(|e| e.to_string())
}

#[tauri::command]
fn open_external(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")) {
        return Err("Only web and email links can be opened.".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn app_info(app: tauri::AppHandle) -> serde_json::Value {
    let pkg = app.package_info();
    serde_json::json!({ "name": pkg.name, "version": pkg.version.to_string(), "os": std::env::consts::OS })
}

// ---------------------------------------------------------------------------
// Licence commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn license_status(lic: State<'_, Licensing>) -> license::Status {
    lic.status()
}

#[tauri::command]
fn license_activate(lic: State<'_, Licensing>, name: String, email: String, key: String) -> Result<license::Status, String> {
    lic.activate(&name, &email, &key)
}

#[tauri::command]
fn license_remove(lic: State<'_, Licensing>) -> license::Status {
    lic.remove()
}

/// The app's own pages load from tauri://localhost (macOS, Linux) or
/// http://tauri.localhost (Windows). Anything else opens in the default browser.
fn is_app_url(url: &tauri::Url) -> bool {
    match url.scheme() {
        "tauri" | "about" | "blob" | "data" => true,
        "http" | "https" => matches!(url.host_str(), Some("tauri.localhost") | Some("localhost") | Some("127.0.0.1")),
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(CloseState::default())
        .setup(|app| {
            let store = app.path().app_config_dir()?.join("granted-folders.json");
            app.manage(Grants::load(store));

            let cfg_dir = app.path().app_config_dir()?;
            let trial = license::TrialStore {
                files: vec![cfg_dir.join("trial.dat"), app.path().app_local_data_dir()?.join("trial.dat")],
                registry: true,
            };
            let lic = Licensing::start(license::config(), cfg_dir.join("licence.json"), trial)?;
            app.manage(lic);

            let handle = app.handle().clone();
            let title = format!("Program Mapping & Gap Analysis Tool v{}", app.package_info().version);
            WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into()))
                .title(title)
                .inner_size(1440.0, 920.0)
                .min_inner_size(1024.0, 680.0)
                .center()
                .on_navigation(move |url| {
                    if is_app_url(url) {
                        return true;
                    }
                    if matches!(url.scheme(), "http" | "https" | "mailto") {
                        let _ = handle.opener().open_url(url.as_str(), None::<&str>);
                    }
                    false
                })
                .build()?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<CloseState>();
                // Ask the page first, so it can warn about unsaved work and release a shared lock.
                // If the page never loaded the bridge, close straight away.
                if state.bridge_ready.load(Ordering::SeqCst) && !state.closing.load(Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.emit_to(window.label(), CLOSE_EVENT, ());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            fs_allowed,
            fs_stat,
            fs_list,
            fs_read,
            fs_write,
            fs_remove,
            pick_folder,
            pick_save_file,
            bridge_ready,
            confirm_discard,
            close_app,
            open_external,
            app_info,
            license_status,
            license_activate,
            license_remove
        ])
        .run(tauri::generate_context!())
        .expect("the Program Mapping app could not start");
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn grants_in(dir: &Path) -> Grants {
        Grants::load(dir.join("cfg").join("granted-folders.json"))
    }

    #[test]
    fn only_granted_paths_are_allowed() {
        let t = tempfile::tempdir().unwrap();
        let shared = t.path().join("shared");
        let other = t.path().join("other");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let g = grants_in(t.path());
        assert!(!g.allows(&shared.join("a.json")));
        g.grant_folder(&shared);
        assert!(g.allows(&shared.join("a.json")));
        assert!(g.allows(&shared.join("new-file-not-yet-made.json")));
        assert!(!g.allows(&other.join("a.json")));
        assert!(!g.allows(&shared.join("..").join("other").join("a.json")));
        assert!(!g.allows(Path::new("relative.json")));
    }

    #[test]
    fn granted_folders_are_remembered() {
        let t = tempfile::tempdir().unwrap();
        let shared = t.path().join("shared");
        std::fs::create_dir_all(&shared).unwrap();
        grants_in(t.path()).grant_folder(&shared);
        let again = grants_in(t.path());
        assert!(again.allows(&shared.join("x.json")));
    }

    #[test]
    fn save_dialog_grants_one_file_only() {
        let t = tempfile::tempdir().unwrap();
        let g = grants_in(t.path());
        let f = t.path().join("report.doc");
        g.grant_file(&f);
        assert!(g.allows(&f));
        assert!(!g.allows(&t.path().join("other.doc")));
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp_file() {
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("work.json");
        write_atomic(&f, b"one").unwrap();
        write_atomic(&f, b"two").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"two");
        let names: Vec<_> = std::fs::read_dir(t.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn app_urls_are_recognised() {
        assert!(is_app_url(&"tauri://localhost/index.html".parse().unwrap()));
        assert!(is_app_url(&"http://tauri.localhost/index.html".parse().unwrap()));
        assert!(!is_app_url(&"https://www.engineersaustralia.org.au/".parse().unwrap()));
    }
}
