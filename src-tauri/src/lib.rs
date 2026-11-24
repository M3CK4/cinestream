#[cfg(all(desktop, not(debug_assertions)))]
use tauri_plugin_updater::UpdaterExt;

#[tauri::command]
async fn check_for_updates(app: tauri::AppHandle) -> Result<Option<String>, String> {
    #[cfg(all(desktop, not(debug_assertions)))]
    {
        let update = app
            .updater_builder()
            .build()
            .map_err(|error| error.to_string())?
            .check()
            .await
            .map_err(|error| error.to_string())?;
        return Ok(update.map(|update| update.version));
    }

    #[cfg(any(not(desktop), debug_assertions))]
    {
        let _ = app;
        Ok(None)
    }
}

#[tauri::command]
async fn install_update(app: tauri::AppHandle) -> Result<(), String> {
    #[cfg(all(desktop, not(debug_assertions)))]
    {
        let update = app
            .updater_builder()
            .build()
            .map_err(|error| error.to_string())?
            .check()
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "No update is currently available.".to_string())?;

        update
            .download_and_install(|_, _| {}, || {})
            .await
            .map_err(|error| error.to_string())?;
        app.restart()
    }

    #[cfg(any(not(desktop), debug_assertions))]
    {
        let _ = app;
        Err("Updates can only be installed in a desktop release build.".to_string())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![check_for_updates, install_update]);

    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());

    builder
        .run(tauri::generate_context!())
        .expect("error while running CineStream");
}
