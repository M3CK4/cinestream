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

    #[cfg(target_os = "android")]
    {
        let _ = app;
        let current = option_env!("CINESTREAM_APP_VERSION")
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(env!("CARGO_PKG_VERSION"));
        let client = reqwest::Client::builder()
            .user_agent("CineStream-Updater")
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(8))
            .build()
            .map_err(|error| error.to_string())?;

        // Try the Tauri updater manifest first, then fall back to the GitHub
        // Releases API (covers releases where only Android APKs were attached).
        let mut latest_version: Option<String> = None;
        if let Ok(response) = client
            .get("https://github.com/M3CK4/cinestream/releases/latest/download/latest.json")
            .send()
            .await
        {
            if response.status().is_success() {
                if let Ok(body) = response.text().await {
                    if let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&body) {
                        latest_version = manifest
                            .get("version")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                    }
                }
            }
        }
        if latest_version.is_none() {
            let response = client
                .get("https://api.github.com/repos/M3CK4/cinestream/releases/latest")
                .header("Accept", "application/vnd.github+json")
                .send()
                .await
                .map_err(|error| error.to_string())?;
            if !response.status().is_success() {
                return Err(format!("Update check returned HTTP {}", response.status()));
            }
            let body = response.text().await.map_err(|error| error.to_string())?;
            let release: serde_json::Value =
                serde_json::from_str(&body).map_err(|error| error.to_string())?;
            latest_version = release
                .get("tag_name")
                .and_then(|v| v.as_str())
                .map(str::to_string);
        }

        let Some(latest) = latest_version else {
            return Ok(None);
        };
        if is_newer_version(&latest, current) {
            return Ok(Some(latest.trim_start_matches('v').to_string()));
        }
        return Ok(None);
    }

    #[cfg(all(not(target_os = "android"), any(not(desktop), debug_assertions)))]
    {
        let _ = app;
        Ok(None)
    }
}

#[cfg(any(target_os = "android", test))]
fn is_newer_version(remote: &str, current: &str) -> bool {
    let parse = |raw: &str| -> Option<([u64; 3], Vec<String>)> {
        let trimmed = raw.trim().trim_start_matches('v');
        let (core, pre) = match trimmed.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (trimmed, None),
        };
        let mut nums = core.split('.');
        let major = nums.next()?.parse().ok()?;
        let minor = nums.next()?.parse().ok()?;
        let patch = nums.next()?.parse().ok()?;
        let prerelease = pre
            .map(|p| p.split('.').map(str::to_string).collect())
            .unwrap_or_default();
        Some(([major, minor, patch], prerelease))
    };

    let (Some((r_core, r_pre)), Some((c_core, c_pre))) = (parse(remote), parse(current)) else {
        return false;
    };
    if r_core != c_core {
        return r_core > c_core;
    }
    match (r_pre.is_empty(), c_pre.is_empty()) {
        (true, true) => false,
        (true, false) => true,
        (false, true) => false,
        (false, false) => {
            for (r, c) in r_pre.iter().zip(c_pre.iter()) {
                if r == c {
                    continue;
                }
                return match (r.parse::<u64>(), c.parse::<u64>()) {
                    (Ok(rn), Ok(cn)) => rn > cn,
                    (Ok(_), Err(_)) => false,
                    (Err(_), Ok(_)) => true,
                    (Err(_), Err(_)) => r > c,
                };
            }
            r_pre.len() > c_pre.len()
        }
    }
}

#[cfg(target_os = "android")]
mod android_updater {
    use jni::{
        objects::{GlobalRef, JClass, JString, JValue},
        JNIEnv, JavaVM,
    };
    use std::sync::OnceLock;

    struct UpdaterBridge {
        vm: JavaVM,
        class: GlobalRef,
    }

    static BRIDGE: OnceLock<UpdaterBridge> = OnceLock::new();

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_cinestream_app_AppUpdater_initNative<'local>(
        env: JNIEnv<'local>,
        class: JClass<'local>,
    ) {
        let Ok(vm) = env.get_java_vm() else { return };
        let Ok(class_ref) = env.new_global_ref(class) else { return };
        let _ = BRIDGE.set(UpdaterBridge { vm, class: class_ref });
    }

    pub fn install_apk(path: &str) -> Result<String, String> {
        let bridge = BRIDGE
            .get()
            .ok_or_else(|| "Android updater bridge is not initialized.".to_string())?;
        let mut env = bridge
            .vm
            .attach_current_thread()
            .map_err(|error| error.to_string())?;
        let jpath = env.new_string(path).map_err(|error| error.to_string())?;
        let result = env
            .call_static_method(
                &bridge.class,
                "installApk",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&jpath)],
            )
            .map_err(|error| error.to_string())?
            .l()
            .map_err(|error| error.to_string())?;
        let status: String = env
            .get_string(&JString::from(result))
            .map_err(|error| error.to_string())?
            .into();
        if let Some(err) = status.strip_prefix("error:") {
            Err(err.to_string())
        } else {
            Ok(status)
        }
    }
}

#[tauri::command]
async fn install_update(app: tauri::AppHandle) -> Result<String, String> {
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

    #[cfg(target_os = "android")]
    {
        let client = reqwest::Client::builder()
            .user_agent("CineStream-Updater")
            .connect_timeout(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .map_err(|error| error.to_string())?;

        let response = client
            .get("https://api.github.com/repos/M3CK4/cinestream/releases/latest")
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .map_err(|error| error.to_string())?;
        if !response.status().is_success() {
            return Err(format!("Could not fetch release info (HTTP {})", response.status()));
        }
        let body = response.text().await.map_err(|error| error.to_string())?;
        let release: serde_json::Value =
            serde_json::from_str(&body).map_err(|error| error.to_string())?;

        let abi_suffix = if cfg!(target_arch = "aarch64") {
            "-arm64.apk"
        } else if cfg!(target_arch = "arm") {
            "-armv7.apk"
        } else {
            return Err("Unsupported Android architecture for in-app updates.".to_string());
        };

        let download_url = release
            .get("assets")
            .and_then(|v| v.as_array())
            .and_then(|assets| {
                assets.iter().find(|asset| {
                    asset
                        .get("name")
                        .and_then(|v| v.as_str())
                        .is_some_and(|name| name.starts_with("CineStream-") && name.ends_with(abi_suffix))
                })
            })
            .and_then(|asset| asset.get("browser_download_url"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("No {abi_suffix} APK found in the latest release."))?;

        let apk_response = client
            .get(download_url)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        if !apk_response.status().is_success() {
            return Err(format!("APK download failed (HTTP {})", apk_response.status()));
        }
        let bytes = apk_response.bytes().await.map_err(|error| error.to_string())?;
        if bytes.len() < 100_000 || !bytes.starts_with(b"PK\x03\x04") {
            return Err("Downloaded file is not a valid APK.".to_string());
        }

        let updates_dir = app
            .path()
            .app_cache_dir()
            .map_err(|error| error.to_string())?
            .join("updates");
        std::fs::create_dir_all(&updates_dir).map_err(|error| error.to_string())?;
        let tmp_path = updates_dir.join("cinestream-update.apk.tmp");
        let apk_path = updates_dir.join("cinestream-update.apk");
        std::fs::write(&tmp_path, &bytes).map_err(|error| error.to_string())?;
        std::fs::rename(&tmp_path, &apk_path).map_err(|error| error.to_string())?;

        let apk_path_str = apk_path.to_string_lossy().to_string();
        return tauri::async_runtime::spawn_blocking(move || android_updater::install_apk(&apk_path_str))
            .await
            .map_err(|error| error.to_string())?;
    }

    #[cfg(all(not(target_os = "android"), any(not(desktop), debug_assertions)))]
    {
        let _ = app;
        Err("Updates can only be installed in a release build.".to_string())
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
            adblock::start_filter_list_update(blocker, app.path().app_cache_dir().ok());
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

#[cfg(test)]
mod tests {
    use super::is_newer_version;

    #[test]
    fn compares_release_and_prerelease_versions() {
        assert!(is_newer_version("0.4.3-42", "0.4.2"));
        assert!(is_newer_version("0.4.3-43", "0.4.3-42"));
        assert!(is_newer_version("v0.4.3", "0.4.3-42"));
        assert!(!is_newer_version("0.4.3-42", "0.4.3-42"));
        assert!(!is_newer_version("0.4.3-41", "0.4.3-42"));
        assert!(!is_newer_version("0.4.2", "0.4.3-42"));
    }
}
