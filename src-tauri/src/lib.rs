mod adblock;
use tauri::Manager;

#[cfg(all(desktop, not(debug_assertions)))]
use tauri_plugin_updater::UpdaterExt;

#[cfg(windows)]
use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::{
                FindWindowExW, HTTOP, HTTOPLEFT, HTTOPRIGHT, HTTRANSPARENT, WM_NCHITTEST,
            },
        },
    },
};

#[cfg(windows)]
// Tauri's native resize overlay otherwise captures the top edge before the WebView.
fn install_top_edge_passthrough(
    window: &tauri::WebviewWindow,
) -> Result<(), Box<dyn std::error::Error>> {
    let hwnd = window.hwnd()?;
    let resize_overlay = unsafe {
        FindWindowExW(
            Some(hwnd),
            None,
            w!("TAURI_DRAG_RESIZE_BORDERS"),
            w!("TAURI_DRAG_RESIZE_WINDOW"),
        )?
    };

    if !unsafe { SetWindowSubclass(resize_overlay, Some(top_edge_hit_test), 1, 0) }.as_bool() {
        return Err(std::io::Error::last_os_error().into());
    }

    Ok(())
}

#[cfg(windows)]
unsafe extern "system" fn top_edge_hit_test(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    _reference_data: usize,
) -> LRESULT {
    let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if message == WM_NCHITTEST
        && [HTTOP as isize, HTTOPLEFT as isize, HTTOPRIGHT as isize].contains(&result.0)
    {
        LRESULT(HTTRANSPARENT as isize)
    } else {
        result
    }
}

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
        .manage(adblock::AdBlocker::new())
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("iframe-adblocker")
                .js_init_script_on_all_frames(adblock::initialization_script())
                .build(),
        )
        .setup(|app| {
            let window_config = app
                .config()
                .app
                .windows
                .iter()
                .find(|window| window.label == "main")
                .ok_or_else(|| std::io::Error::other("Main window configuration is unavailable"))?;
            let window_builder =
                tauri::WebviewWindowBuilder::from_config(app.handle(), window_config)?
                    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);
            // Stops ads from redirecting the whole window. Windows only: on macOS and
            // Linux this callback also sees iframes and would block the video players.
            #[cfg(windows)]
            let window_builder =
                window_builder.on_navigation(|url| adblock::is_app_page(url.as_str()));
            #[cfg_attr(not(windows), allow(unused_variables))]
            let window = window_builder.build()?;

            let blocker = app.state::<adblock::AdBlocker>().inner().clone();
            #[cfg(windows)]
            {
                adblock::install(&window, blocker.clone())?;
                install_top_edge_passthrough(&window)?;
            }
            #[cfg(target_os = "android")]
            adblock::android::register(blocker.clone());
            adblock::start_filter_list_update(blocker);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            check_for_updates,
            install_update,
            should_block_request
        ]);

    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());

    builder
        .run(tauri::generate_context!())
        .expect("error while running CineStream");
}

#[tauri::command]
fn should_block_request(
    blocker: tauri::State<'_, adblock::AdBlocker>,
    url: String,
    source_url: String,
    request_type: String,
    method: String,
) -> Result<bool, String> {
    blocker.should_block_request(&url, &source_url, &request_type, &method)
}
