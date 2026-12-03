mod accounts;
mod adblock;
mod anime;
use tauri::Manager;

#[cfg(target_os = "android")]
#[jni022::jni_mangle("com.cinestream.app.MainActivity")]
pub fn initialize_rustls_platform_verifier<'local>(
    mut env: jni022::EnvUnowned<'local>,
    _class: jni022::objects::JClass<'local>,
    context: jni022::objects::JObject<'local>,
) {
    env.with_env(|env| rustls_platform_verifier::android::init_with_env(env, context))
        .resolve::<jni022::errors::ThrowRuntimeExAndDefault>();
}

use tauri::http::header::CONTENT_TYPE;
use tauri::http::{Response, StatusCode};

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
        // Manga page image proxy (Referer-restricted CDNs, e.g. MangaPill).
        // mangaimg://... on Linux/macOS, http://mangaimg.localhost/... on Windows.
        .register_uri_scheme_protocol("mangaimg", |_context, request| {
            // `http::Uri` has no `as_str()` (that's on its Authority/PathAndQuery
            // parts) — it only implements Display, so round-trip via to_string().
            let uri = request.uri().to_string();
            match handle_mangaimg_request(&uri) {
                Ok((bytes, content_type)) => Response::builder()
                    .status(StatusCode::OK)
                    .header(CONTENT_TYPE, content_type)
                    .header("Cache-Control", "public, max-age=86400")
                    .header("Access-Control-Allow-Origin", "*")
                    .body(bytes)
                    .unwrap_or_else(|_| error_response()),
                Err(_) => Response::builder()
                    .status(StatusCode::BAD_GATEWAY)
                    .header("Access-Control-Allow-Origin", "*")
                    .body(Vec::new())
                    .unwrap_or_else(|_| error_response()),
            }
        })
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("iframe-adblocker")
                .js_init_script_on_all_frames(adblock::initialization_script())
                .build(),
        )
        .setup(|app| {
            // Manga page images are cached on disk (bounded, oldest pruned)
            // so chapters load instantly after the first view.
            anime::init_image_cache_dir(app.path().app_cache_dir().ok());
            // Local account database (Login / Register without a hosted
            // backend) — one JSON file per device in the app-data directory.
            app.manage(accounts::AccountStore::new(
                app.path().app_data_dir().ok().map(|dir| dir.join("accounts.json")),
            ));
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
            should_block_request,
            accounts::auth_register,
            accounts::auth_login,
            accounts::auth_me,
            accounts::auth_logout,
            accounts::session_save,
            accounts::session_load,
            accounts::session_clear,
            anime::mangapill_full_chapters,
            anime::mangapill_chapter_pages,
            anime::mangadex_request,
            anime::filler_list
        ]);

    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());

    builder
        .run(tauri::generate_context!())
        .expect("error while running CineStream");
}

fn error_response() -> Response<Vec<u8>> {
    Response::builder()
        .status(StatusCode::INTERNAL_SERVER_ERROR)
        .body(Vec::new())
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

fn handle_mangaimg_request(uri: &str) -> Result<(Vec<u8>, String), String> {
    let parsed = tauri::Url::parse(uri).map_err(|error| error.to_string())?;
    let image_url = parsed
        .query_pairs()
        .find(|(key, _)| key == "url")
        .map(|(_, value)| value.into_owned())
        .ok_or_else(|| "Missing url parameter".to_string())?;
    tauri::async_runtime::block_on(anime::proxy_image(&image_url))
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
