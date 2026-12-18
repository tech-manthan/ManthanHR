//! The ManthanHR desktop app: a window around the same web screens, talking to
//! a ManthanHR server whose address the user types in on first start.
//! Nothing here holds company data; it all stays on the server.

use tauri_plugin_dialog::DialogExt;

/// Asks where to save a file (an export, a resume or a calendar invite) and
/// writes it there. Returns false if the person closed the dialog.
#[tauri::command]
async fn save_file(app: tauri::AppHandle, name: String, bytes: Vec<u8>) -> Result<bool, String> {
    let safe: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || " ._-()".contains(c) { c } else { '_' })
        .collect();
    let (tx, rx) = std::sync::mpsc::channel();
    app.dialog().file().set_file_name(&safe).save_file(move |p| {
        let _ = tx.send(p);
    });
    let picked = tauri::async_runtime::spawn_blocking(move || rx.recv().ok().flatten())
        .await
        .map_err(|e| e.to_string())?;
    let Some(path) = picked else { return Ok(false) };
    let path = path.into_path().map_err(|e| e.to_string())?;
    std::fs::write(&path, bytes).map_err(|e| format!("Couldn't save the file: {e}"))?;
    Ok(true)
}

/// Opens a web, email or WhatsApp link in the person's own browser or app.
#[tauri::command]
fn open_link(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let ok = url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:");
    if !ok {
        return Err("Only web and email links can be opened.".into());
    }
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![save_file, open_link])
        .run(tauri::generate_context!())
        .expect("ManthanHR could not start");
}
