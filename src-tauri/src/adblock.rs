use adblock::{
    lists::{FilterSet, ParseOptions, RuleTypes},
    request::Request,
    Engine,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BLOCKED_AD_HOSTS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "googletagservices.com",
    "adnxs.com",
    "adform.net",
    "adsrvr.org",
    "taboola.com",
    "outbrain.com",
    "popads.net",
    "popcash.net",
    "propellerads.com",
    "exoclick.com",
    "exosrv.com",
    "exdynsrv.com",
    "trafficjunky.net",
    "juicyads.com",
    "onclickads.net",
    "adsterra.com",
    // Streaming-embed ad & pop-under networks (e.g. Server 2 / vidsrc.to)
    "acscdn.com",
    "alwingulla.com",
    "highperformanceformat.com",
    "effectivegatecpm.com",
    "profitablegatecpm.com",
    "monetag.com",
    "onclickalgo.com",
    "clickadu.com",
    "hilltopads.com",
    "a-ads.com",
    "galaksion.com",
    "realsrv.com",
    "magsrv.com",
    "tsyndicate.com",
    "adskeeper.com",
    "mgid.com",
    "rtmark.net",
    "pemsrv.com",
    "whos.amung.us",
    "histats.com",
    "admaven.com",
    "ad-maven.com",
    "popmyads.com",
    "trafficstars.com",
    "clickaine.com",
    "bidvertiser.com",
    "zeroredirect1.com",
    "onclkds.com",
    "a-mo.net",
    "richads.com",
    "adspyglass.com",
    "plugrush.com",
    "bidgear.com",
    "adcash.com",
    "yllix.com",
    "evadav.com",
    "pushame.com",
    "notix.io",
    "propush.me",
    "al5sm.com",
    "izooto.com",
    "bvtpk.com",
    "jads.co",
    "syndication.exdynsrv.com",
    "creative.xlviiirdr.com",
    "xlviiirdr.com",
    "magsrv.com",
    "shorte.st",
    "adf.ly",
    "ouo.io",
    "shrinkme.io",
    "linkvertise.com",
];

// Built-in path/domain rules for aggressive streaming-embed popups & redirects
// (loaded immediately before remote lists finish downloading).
const STREAMING_AD_RULES: &[&str] = &[
    "||vidsrc.to/af.js^",
    "||vidsrc.me/af.js^",
    "||vidsrc.xyz/af.js^",
    "||vidsrc.net/af.js^",
    "||vidsrc.icu/af.js^",
    "||vidsrc.to/ads^",
    "||vidsrc.to/popup^",
    "/af.js$script,third-party",
    "/popunder.js$script",
    "/popup.js$script",
    "||acscdn.com^$all",
    "||alwingulla.com^$all",
    "||monetag.com^$all",
    "||effectivegatecpm.com^$all",
    "||profitablegatecpm.com^$all",
    "||highperformanceformat.com^$all",
];

const EASYLIST_URL: &str = "https://easylist.to/easylist/easylist.txt";
const EASYPRIVACY_URL: &str = "https://easylist.to/easylist/easyprivacy.txt";
// Extra lists aimed at the pop-up ad networks that streaming embeds tend to use.
const UBLOCK_FILTERS_URL: &str =
    "https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/filters.txt";
const UBLOCK_BADWARE_URL: &str =
    "https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/badware.txt";
const UBLOCK_RESOURCE_ABUSE_URL: &str =
    "https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/resource-abuse.txt";
const ADGUARD_BASE_URL: &str =
    "https://filters.adtidy.org/extension/ublock/filters/2.txt";
const PETER_LOWE_URL: &str =
    "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=adblockplus&showintro=0&mimetype=plaintext";
const FILTER_LIST_URLS: &[(&str, &str)] = &[
    ("easylist.txt", EASYLIST_URL),
    ("easyprivacy.txt", EASYPRIVACY_URL),
    ("ublock-filters.txt", UBLOCK_FILTERS_URL),
    ("ublock-badware.txt", UBLOCK_BADWARE_URL),
    ("ublock-resource-abuse.txt", UBLOCK_RESOURCE_ABUSE_URL),
    ("adguard-base.txt", ADGUARD_BASE_URL),
    ("peter-lowe.txt", PETER_LOWE_URL),
];
const MAX_FILTER_LIST_SIZE: usize = 16 * 1024 * 1024;
const TMDB_API_ORIGIN: &str = "https://api.themoviedb.org";
const ANILIST_API_ORIGIN: &str = "https://graphql.anilist.co";
const JIKAN_API_ORIGIN: &str = "https://api.jikan.moe";
// The app's own data endpoints must never be treated as ads. Both API bases are
// optional (offline mode runs with them unset), so read them defensively: the
// values are embedded by build.rs from `.env` via `cargo:rustc-env` and stay
// `None` when no `.env` exists — the crate then still compiles and runs.
const CINESTREAM_API_BASE: Option<&str> = option_env!("CINESTREAM_API_BASE");
const ANISTREAM_API_BASE: Option<&str> = option_env!("ANISTREAM_API_BASE");

#[derive(Clone)]
pub struct AdBlocker {
    engine: Arc<Mutex<Engine>>,
}

impl AdBlocker {
    pub fn new() -> Self {
        Self {
            engine: Arc::new(Mutex::new(engine_from_lists(&[]))),
        }
    }

    pub fn should_block_request(
        &self,
        url: &str,
        source_url: &str,
        request_type: &str,
        method: &str,
    ) -> Result<bool, String> {
        if is_app_api_url(url) {
            return Ok(false);
        }

        let request = Request::new(url, source_url, request_type, method)
            .map_err(|error| error.to_string())?;
        let engine = self
            .engine
            .lock()
            .map_err(|error| format!("Adblock engine lock failed: {error}"))?;

        Ok(engine.check_network_request(&request).should_block())
    }

    fn replace_filter_lists(&self, lists: &[String]) -> Result<(), String> {
        let replacement = engine_from_lists(lists);
        let mut engine = self
            .engine
            .lock()
            .map_err(|error| format!("Adblock engine lock failed: {error}"))?;
        *engine = replacement;
        Ok(())
    }
}

fn is_app_api_url(url: &str) -> bool {
    let lowered = url.to_ascii_lowercase();
    [
        CINESTREAM_API_BASE,
        ANISTREAM_API_BASE,
        Some(TMDB_API_ORIGIN),
        Some(ANILIST_API_ORIGIN),
        Some(JIKAN_API_ORIGIN),
    ]
        .into_iter()
        .flatten()
        .map(|base| base.trim().trim_end_matches('/').to_ascii_lowercase())
        // An empty base (offline mode) would otherwise match every URL.
        .filter(|base| !base.is_empty())
        .any(|base| {
            lowered == base
                || lowered
                    .strip_prefix(base.as_str())
                    .is_some_and(|suffix| {
                        suffix.starts_with('/')
                            || suffix.starts_with('?')
                            || suffix.starts_with('#')
                    })
        })
}

/// True for the app's own bundled pages (the only thing the main window may show).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_app_page(url: &str) -> bool {
    let Ok(url) = tauri::Url::parse(url) else {
        return false;
    };
    let host = url.host_str().unwrap_or_default();
    match url.scheme() {
        "tauri" => host == "localhost",
        "about" => url.path() == "blank",
        "http" | "https" => {
            host == "tauri.localhost"
                // `cargo tauri dev` serves the UI from a local dev server.
                || (cfg!(debug_assertions) && (host == "localhost" || host == "127.0.0.1"))
        }
        _ => false,
    }
}

fn engine_from_lists(lists: &[String]) -> Engine {
    let mut filter_set = FilterSet::new(false);
    let parse_options = ParseOptions {
        rule_types: RuleTypes::NetworkOnly,
        ..ParseOptions::default()
    };
    let fallback_rules = BLOCKED_AD_HOSTS
        .iter()
        .map(|domain| format!("||{domain}^"))
        .chain(STREAMING_AD_RULES.iter().map(|rule| (*rule).to_string()))
        .collect::<Vec<_>>()
        .join("\n");
    filter_set.add_filter_list(fallback_rules, parse_options);
    for list in lists {
        filter_set.add_filter_list(list.clone(), parse_options);
    }
    Engine::new_with_filter_set(filter_set)
}

pub fn start_filter_list_update(blocker: AdBlocker, cache_dir: Option<std::path::PathBuf>) {
    let list_cache_dir = cache_dir.map(|dir| dir.join("adblock-lists"));

    // 1. Load cached filter lists immediately so Server 2 ads are blocked
    //    from the very first second after app launch (no download wait).
    if let Some(dir) = list_cache_dir.clone() {
        let cached_blocker = blocker.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let mut cached = Vec::new();
            for (name, _) in FILTER_LIST_URLS {
                if let Ok(text) = std::fs::read_to_string(dir.join(name)) {
                    if !text.trim().is_empty() {
                        cached.push(text);
                    }
                }
            }
            if !cached.is_empty() {
                let _ = cached_blocker.replace_filter_lists(&cached);
            }
        });
    }

    // 2. Refresh lists from the network in the background and update cache.
    tauri::async_runtime::spawn(async move {
        let client = match reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent(concat!("CineStream/", env!("CARGO_PKG_VERSION")))
            .build()
        {
            Ok(client) => client,
            Err(error) => {
                eprintln!("CineStream filter-list update failed; using fallback rules: {error}");
                return;
            }
        };

        if let Some(ref dir) = list_cache_dir {
            let _ = std::fs::create_dir_all(dir);
        }

        // One list failing must not throw away the others.
        let mut lists = Vec::new();
        for (name, url) in FILTER_LIST_URLS {
            match download_filter_list(&client, url).await {
                Ok(list) => {
                    if let Some(ref dir) = list_cache_dir {
                        let _ = std::fs::write(dir.join(name), &list);
                    }
                    lists.push(list);
                }
                Err(error) => {
                    eprintln!("CineStream skipped a filter list ({name}): {error}");
                    if let Some(ref dir) = list_cache_dir {
                        if let Ok(cached) = std::fs::read_to_string(dir.join(name)) {
                            if !cached.trim().is_empty() {
                                lists.push(cached);
                            }
                        }
                    }
                }
            }
        }
        if lists.is_empty() {
            eprintln!("CineStream has no downloaded filter lists; using fallback rules");
            return;
        }

        match tauri::async_runtime::spawn_blocking(move || blocker.replace_filter_lists(&lists))
            .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                eprintln!("CineStream filter-list update failed; using fallback rules: {error}");
            }
            Err(error) => {
                eprintln!(
                    "CineStream filter-list compilation failed; using fallback rules: {error}"
                );
            }
        }
    });
}

async fn download_filter_list(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| format!("Could not download {url}: {error}"))?
        .error_for_status()
        .map_err(|error| format!("Filter-list request failed for {url}: {error}"))?;

    if response
        .content_length()
        .is_some_and(|length| length > MAX_FILTER_LIST_SIZE as u64)
    {
        return Err(format!("Filter list from {url} exceeds the size limit"));
    }

    let contents = response
        .bytes()
        .await
        .map_err(|error| format!("Could not read filter list from {url}: {error}"))?;
    if contents.len() > MAX_FILTER_LIST_SIZE {
        return Err(format!("Filter list from {url} exceeds the size limit"));
    }

    let text = String::from_utf8(contents.to_vec())
        .map_err(|error| format!("Filter list from {url} is not valid UTF-8: {error}"))?;
    if !text
        .lines()
        .any(|line| !line.trim().is_empty() && !line.trim_start().starts_with('!'))
    {
        return Err(format!("Filter list from {url} contains no rules"));
    }
    Ok(text)
}

pub fn initialization_script() -> String {
    let hosts =
        serde_json::to_string(BLOCKED_AD_HOSTS).expect("static ad-block host list must serialize");
    format!(
        "window.__CINESTREAM_BLOCKED_AD_HOSTS__={hosts};\nwindow.__CINESTREAM_NATIVE_REQUEST_FILTER__={};\n{}",
        cfg!(any(windows, target_os = "android")),
        include_str!("adblock.js")
    )
}

#[cfg(windows)]
pub fn install(window: &tauri::WebviewWindow, blocker: AdBlocker) -> tauri::Result<()> {
    window.with_webview(move |webview| {
        if let Err(error) = install_webview_filter(&webview, blocker) {
            eprintln!("CineStream ad blocker initialization failed: {error}");
        }
    })
}

#[cfg(windows)]
fn install_webview_filter(
    webview: &tauri::webview::PlatformWebview,
    blocker: AdBlocker,
) -> windows::core::Result<()> {
    use webview2_com::{
        take_pwstr,
        Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_22, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
            COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
        },
        WebResourceRequestedEventHandler,
    };
    use windows::{
        core::{w, Interface},
        Win32::System::Com::IStream,
    };

    let core = unsafe { webview.controller().CoreWebView2()? };
    let environment = webview.environment();
    // The old AddWebResourceRequestedFilter misses requests made inside cross-origin
    // iframes (the video players) and by shared/service workers.
    unsafe {
        match core.cast::<ICoreWebView2_22>() {
            Ok(core_22) => core_22.AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?,
            Err(_) => {
                eprintln!("CineStream: update the WebView2 Runtime to filter ads inside iframes");
                core.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
            }
        }
    }

    let source_webview = core.clone();
    let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let request = unsafe { args.Request()? };
        let mut uri = windows::core::PWSTR::null();
        unsafe { request.Uri(&mut uri)? };
        let url = take_pwstr(uri);
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Ok(());
        }
        if is_app_api_url(&url) {
            return Ok(());
        }

        // Use the requesting frame (Referer), not the app page, so that third-party
        // and $domain= rules match. Fall back to the app page if there is no Referer.
        let headers = unsafe { request.Headers()? };
        let mut referer = windows::core::PWSTR::null();
        let source_url = if unsafe { headers.GetHeader(w!("Referer"), &mut referer) }.is_ok() {
            take_pwstr(referer)
        } else {
            let mut source = windows::core::PWSTR::null();
            unsafe { source_webview.Source(&mut source)? };
            take_pwstr(source)
        };
        let mut method = windows::core::PWSTR::null();
        unsafe { request.Method(&mut method)? };
        let method = take_pwstr(method);
        let mut resource_context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
        unsafe { args.ResourceContext(&mut resource_context)? };
        let request_type = match resource_context {
            // The app itself is never http-filtered here, so these are iframes.
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT if !is_app_page(&url) => "subdocument",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "document",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
            | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => "xmlhttprequest",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => "ping",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
            _ => "other",
        };

        match blocker.should_block_request(&url, &source_url, request_type, &method) {
            Ok(true) => {
                let response = unsafe {
                    environment.CreateWebResourceResponse(
                        None::<&IStream>,
                        204,
                        w!("No Content"),
                        w!(""),
                    )?
                };
                unsafe { args.SetResponse(&response)? };
            }
            Ok(false) => {}
            Err(error) => eprintln!("CineStream could not evaluate a WebView2 request: {error}"),
        }
        Ok(())
    }));

    let mut token = 0;
    unsafe { core.add_WebResourceRequested(&handler, &mut token)? };
    Ok(())
}

/// Lets the Kotlin WebViewClient ask the same engine (see AdBlock.kt).
#[cfg(target_os = "android")]
pub mod android {
    use super::AdBlocker;
    use jni::{
        objects::{JClass, JString},
        sys::{jboolean, JNI_FALSE},
        JNIEnv,
    };
    use std::sync::OnceLock;

    static BLOCKER: OnceLock<AdBlocker> = OnceLock::new();

    pub fn register(blocker: AdBlocker) {
        let _ = BLOCKER.set(blocker);
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_cinestream_app_AdBlock_shouldBlock<'local>(
        mut env: JNIEnv<'local>,
        _class: JClass<'local>,
        url: JString<'local>,
        source_url: JString<'local>,
        request_type: JString<'local>,
        method: JString<'local>,
    ) -> jboolean {
        let Some(blocker) = BLOCKER.get() else {
            return JNI_FALSE;
        };
        let mut read = |value: &JString<'local>| env.get_string(value).map(String::from);
        let (Ok(url), Ok(source_url), Ok(request_type), Ok(method)) = (
            read(&url),
            read(&source_url),
            read(&request_type),
            read(&method),
        ) else {
            return JNI_FALSE;
        };
        // A URL the engine cannot parse is allowed through.
        blocker
            .should_block_request(&url, &source_url, &request_type, &method)
            .unwrap_or(false)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        is_app_api_url, is_app_page, AdBlocker, ANILIST_API_ORIGIN, JIKAN_API_ORIGIN,
        TMDB_API_ORIGIN,
    };

    #[test]
    fn only_app_pages_may_take_over_the_window() {
        assert!(is_app_page("http://tauri.localhost/index.html"));
        assert!(is_app_page("tauri://localhost/"));
        assert!(is_app_page("about:blank"));
        assert!(!is_app_page("https://tauri.localhost.evil.example/"));
        assert!(!is_app_page("https://popads.net/landing"));
        assert!(!is_app_page("intent://open#Intent;end"));
    }

    #[test]
    fn blocks_ad_iframes_but_not_player_iframes() {
        let blocker = AdBlocker::new();
        let check = |url| {
            blocker
                .should_block_request(url, "https://vidsrc.to/", "subdocument", "GET")
                .unwrap()
        };
        assert!(check("https://popads.net/frame.html"));
        assert!(!check("https://vidlink.pro/movie/1"));
    }

    #[test]
    fn applies_fallback_rules_without_matching_domain_lookalikes() {
        let blocker = AdBlocker::new();
        assert!(blocker
            .should_block_request(
                "https://ads.doubleclick.net/banner.js",
                "https://cinestream.app/",
                "script",
                "GET",
            )
            .unwrap());
        assert!(!blocker
            .should_block_request(
                "https://notdoubleclick.net/video.mp4",
                "https://cinestream.app/",
                "media",
                "GET",
            )
            .unwrap());
        assert!(!blocker
            .should_block_request(
                "https://vidlink.pro/tv/123/1/1",
                "https://cinestream.app/",
                "document",
                "GET",
            )
            .unwrap());
    }

    #[test]
    fn rejects_invalid_request_urls() {
        let blocker = AdBlocker::new();
        assert!(blocker
            .should_block_request("not a url", "https://cinestream.app/", "other", "GET")
            .is_err());
    }

    #[test]
    fn skips_matching_for_app_data_apis() {
        let blocker = AdBlocker::new();
        blocker
            .replace_filter_lists(&[
                String::from("||api.themoviedb.org^"),
                String::from("||graphql.anilist.co^"),
                String::from("||api.jikan.moe^"),
            ])
            .unwrap();

        for url in [
            "https://api.themoviedb.org/3/tv/123",
            "https://graphql.anilist.co/",
            "https://api.jikan.moe/v4/anime/1",
        ] {
            assert!(!blocker
                .should_block_request(url, "https://cinestream.app/", "xmlhttprequest", "GET")
                .unwrap());
        }
        assert!(is_app_api_url(TMDB_API_ORIGIN));
        assert!(is_app_api_url(ANILIST_API_ORIGIN));
        assert!(is_app_api_url(JIKAN_API_ORIGIN));
        assert!(is_app_api_url(&format!(
            "{TMDB_API_ORIGIN}/api/shows"
        )));
        assert!(!is_app_api_url(&format!(
            "{TMDB_API_ORIGIN}.attacker.example"
        )));
        assert!(!is_app_api_url("https://graphql.anilist.co.attacker.example/"));
        assert!(!blocker
            .should_block_request(
                &format!("{TMDB_API_ORIGIN}/api/shows"),
                "https://cinestream.app/",
                "xmlhttprequest",
                "GET",
            )
            .unwrap());
    }

    #[test]
    fn applies_downloaded_filter_rules_and_exceptions() {
        let blocker = AdBlocker::new();
        blocker
            .replace_filter_lists(&[String::from(
                "||ads.example^\n@@||ads.example/allowed.js$script,domain=site.example",
            )])
            .unwrap();

        assert!(blocker
            .should_block_request(
                "https://ads.example/banner.js",
                "https://site.example/",
                "script",
                "GET",
            )
            .unwrap());
        assert!(!blocker
            .should_block_request(
                "https://ads.example/allowed.js",
                "https://site.example/",
                "script",
                "GET",
            )
            .unwrap());
    }
}

