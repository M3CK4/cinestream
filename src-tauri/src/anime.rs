// anime.rs — native Rust port of the AniStream Cloudflare Worker.
//
// The original AniStream shipped with a JavaScript Worker that proxied
// MangaDex, scraped MangaPill chapter lists/pages and looked up filler
// episode lists. As a desktop app there is no Worker, so the same logic
// lives here and is exposed to the UI through Tauri commands:
//
//   mangapill_full_chapters(title)  → complete chapter list for a title
//   mangapill_chapter_pages(path)   → page image URLs for one chapter
//   mangadex_request(path)          → allowlisted MangaDex API proxy
//   filler_list(title)              → filler-episode map for a title
//
// Manga page images are streamed through the `mangaimg://` protocol
// (see lib.rs) so Referer-protected CDNs keep working inside the webview.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::error::Error;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36";
const MANGADEX_UA: &str = "AniStream/1.0";
const MANGADEX_API: &str = "https://api.mangadex.org";
const MANGAPILL: &str = "https://mangapill.com";
const FILLER_API: &str = "https://anime-watch.doncarson06.workers.dev/api/animefillerlist/shows";
const HTML_REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const JSON_REQUEST_TIMEOUT: Duration = Duration::from_secs(12);

// ---- shared HTTP clients -------------------------------------------------
// One client per user agent, built once: connections (and TLS handshakes)
// are reused across requests, which is the single biggest speed-up for the
// manga image proxy compared to building a client per request.
static DESKTOP_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
static MANGADEX_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();

fn build_client(ua: &str) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(ua)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .pool_idle_timeout(Duration::from_secs(90))
        .build()
        .map_err(|error| format!("Could not create HTTP client: {error}"))
}

fn desktop_client() -> Result<&'static reqwest::Client, String> {
    DESKTOP_CLIENT
        .get_or_init(|| build_client(DESKTOP_UA))
        .as_ref()
        .map_err(Clone::clone)
}

fn mangadex_client() -> Result<&'static reqwest::Client, String> {
    MANGADEX_CLIENT
        .get_or_init(|| build_client(MANGADEX_UA))
        .as_ref()
        .map_err(Clone::clone)
}

fn format_reqwest_error(error: reqwest::Error) -> String {
    let mut sources = Vec::new();
    let mut source = error.source();
    while let Some(cause) = source {
        sources.push(cause.to_string());
        source = cause.source();
    }

    let message = error.without_url().to_string();
    if sources.is_empty() {
        message
    } else {
        format!("{message}: {}", sources.join(": "))
    }
}

// ---- manga image caches --------------------------------------------------
// Pages are requested again and again (reader paging, prefetched pages,
// reopening chapters). A memory cache serves repeats instantly and a disk
// cache survives app restarts, so only the first view of a page hits the CDN.
const IMAGE_MEMORY_CACHE_BYTES: usize = 48 * 1024 * 1024;
const IMAGE_DISK_CACHE_BYTES: usize = 512 * 1024 * 1024;

static IMAGE_MEMORY_CACHE: OnceLock<Mutex<MemoryCache>> = OnceLock::new();
static IMAGE_CACHE_DIR: OnceLock<Option<PathBuf>> = OnceLock::new();

struct MemoryCache {
    map: HashMap<String, (Vec<u8>, String)>,
    order: Vec<String>,
    total_bytes: usize,
}

/// Called once during setup with the app cache directory (or None).
pub fn init_image_cache_dir(dir: Option<PathBuf>) {
    let resolved = dir.and_then(|base| {
        let target = base.join("manga-images");
        std::fs::create_dir_all(&target).ok().map(|_| target)
    });
    if let Some(dir) = resolved.as_ref() {
        prune_disk_cache(dir);
    }
    let _ = IMAGE_CACHE_DIR.set(resolved);
    let _ = IMAGE_MEMORY_CACHE.set(Mutex::new(MemoryCache {
        map: HashMap::new(),
        order: Vec::new(),
        total_bytes: 0,
    }));
}

fn cache_key(url: &str) -> String {
    // FNV-1a 64 — stable across runs, no extra dependency needed.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn entry_cost(url: &str, bytes: &[u8], content_type: &str) -> usize {
    bytes.len() + content_type.len() + url.len() * 2
}

fn remember_in_memory_cache(url: &str, bytes: &[u8], content_type: &str) {
    let Some(cache_mutex) = IMAGE_MEMORY_CACHE.get() else { return };
    let Ok(mut guard) = cache_mutex.lock() else { return };
    let cost = entry_cost(url, bytes, content_type);
    if guard.map.contains_key(url) || cost > IMAGE_MEMORY_CACHE_BYTES {
        return;
    }
    while guard.total_bytes + cost > IMAGE_MEMORY_CACHE_BYTES {
        let Some(oldest) = guard.order.first().cloned() else { break };
        if let Some(removed) = guard.map.remove(&oldest) {
            guard.total_bytes -= entry_cost(&oldest, &removed.0, &removed.1);
        }
        guard.order.remove(0);
    }
    guard.order.push(url.to_string());
    guard.total_bytes += cost;
    guard.map.insert(url.to_string(), (bytes.to_vec(), content_type.to_string()));
}

fn disk_cache_paths(dir: &PathBuf, url: &str) -> (PathBuf, PathBuf) {
    let key = cache_key(url);
    (dir.join(format!("{key}.img")), dir.join(format!("{key}.meta")))
}

fn store_in_disk_cache(dir: &PathBuf, url: &str, bytes: &[u8], content_type: &str) {
    let (image_path, meta_path) = disk_cache_paths(dir, url);
    let _ = std::fs::write(image_path, bytes);
    let _ = std::fs::write(meta_path, content_type);
}

/// Keeps the on-disk page cache bounded: oldest files first.
fn prune_disk_cache(dir: &PathBuf) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("img") {
                return None;
            }
            let size = entry.metadata().ok()?.len();
            let modified = entry.metadata().ok().and_then(|meta| meta.modified().ok())?;
            Some((path, size, modified))
        })
        .collect();
    let total: u64 = files.iter().map(|(_, size, _)| size).sum();
    if total <= IMAGE_DISK_CACHE_BYTES as u64 {
        return;
    }
    files.sort_by_key(|(_, _, modified)| *modified);
    let mut remaining = total;
    for (path, size, _) in files {
        if remaining <= IMAGE_DISK_CACHE_BYTES as u64 {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            remaining -= size;
        }
        let _ = std::fs::remove_file(path.with_extension("meta"));
    }
}

async fn fetch_text(url: &str) -> Result<String, String> {
    let client = desktop_client()?;
    let response = client
        .get(url)
        .timeout(HTML_REQUEST_TIMEOUT)
        .header("Accept", "text/html,application/json;q=0.9,*/*;q=0.8")
        .send()
        .await
        .map_err(format_reqwest_error)?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }
    response.text().await.map_err(format_reqwest_error)
}

async fn fetch_json(
    url: &str,
    client: Result<&'static reqwest::Client, String>,
    accept: &str,
) -> Result<Value, String> {
    let response = client?
        .get(url)
        .timeout(JSON_REQUEST_TIMEOUT)
        .header("Accept", accept)
        .send()
        .await
        .map_err(format_reqwest_error)?;
    let status = response.status();
    let body = response.text().await.map_err(format_reqwest_error)?;
    if !status.is_success() {
        return Err(format!("HTTP {status}"));
    }
    serde_json::from_str(&body).map_err(|error| format!("Invalid JSON from {url}: {error}"))
}

/// MangaPill slug candidates, mirroring the AniStream frontend helper.
fn slug_candidates(title: &str) -> Vec<String> {
    let lower = title.to_lowercase();
    let standard: String = lower
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == ' ' || *c == '-')
        .collect();
    let standard = standard.trim().split_whitespace().collect::<Vec<_>>().join("-");

    let mut slugs = vec![standard.clone()];
    if standard.contains("attack-on-titan") {
        slugs.push("attack-titan".to_string());
    }
    if standard.contains("my-hero-academia") {
        slugs.push("boku-no-hero-academia".to_string());
    }
    let stripped_words = ["on", "the", "a", "of", "no"];
    let stripped = standard
        .split('-')
        .filter(|word| !stripped_words.contains(&word))
        .collect::<Vec<_>>()
        .join("-");
    if !stripped.is_empty() && !slugs.contains(&stripped) {
        slugs.push(stripped);
    }
    slugs.retain(|slug| !slug.is_empty() && slug != "-");
    slugs
}

/// GET /api/manga/full-chapters?title=... in the original Worker.
/// Scrapes MangaPill: search page → first manga → its complete chapter list.
#[tauri::command]
pub async fn mangapill_full_chapters(title: String) -> Result<Value, String> {
    let query = title.trim().to_string();
    if query.is_empty() {
        return Ok(json!({ "chapters": [] }));
    }

    let mut request_succeeded = false;
    let mut request_errors = Vec::new();
    for slug in slug_candidates(&query) {
        let search_url = format!("{MANGAPILL}/search?q={}", urlencode(&slug));
        let search_html = match fetch_text(&search_url).await {
            Ok(html) => {
                request_succeeded = true;
                html
            }
            Err(error) => {
                request_errors.push(error);
                continue;
            }
        };

        let manga_match = regex::Regex::new(r#"href="(/manga/\d+/[^"]+)""#).unwrap();
        let Some(manga_capture) = manga_match.captures(&search_html) else {
            continue;
        };
        let manga_path = manga_capture.get(1).map(|m| m.as_str()).unwrap_or_default();
        let manga_url = format!("{MANGAPILL}{manga_path}");

        let manga_html = match fetch_text(&manga_url).await {
            Ok(html) => {
                request_succeeded = true;
                html
            }
            Err(error) => {
                request_errors.push(error);
                continue;
            }
        };

        let chapter_regex =
            regex::Regex::new(r#"(?is)href="(/chapters/[^"]+)"[^>]*>\s*Chapter\s+([0-9.]+)\s*<"#)
                .unwrap();
        let mut chapters: Vec<Value> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for capture in chapter_regex.captures_iter(&manga_html) {
            let path = capture.get(1).map(|m| m.as_str()).unwrap_or_default();
            let number = capture.get(2).map(|m| m.as_str()).unwrap_or_default();
            if seen.iter().any(|n| n == number) {
                continue;
            }
            seen.push(number.to_string());
            chapters.push(json!({
                "id": format!("mp:{path}"),
                "source": "mangapill",
                "path": path,
                "number": number,
                "title": ""
            }));
        }

        if !chapters.is_empty() {
            return Ok(json!({ "source": "mangapill", "chapters": chapters }));
        }
    }

    if !request_succeeded && !request_errors.is_empty() {
        return Err(format!(
            "MangaPill requests failed: {}",
            request_errors.join("; ")
        ));
    }

    Ok(json!({ "chapters": [] }))
}

/// GET /api/manga/chapter-pages?path=/chapters/... in the original Worker.
/// Returns the raw CDN image URLs of one MangaPill chapter. The UI wraps
/// them in the `mangaimg://` proxy protocol before loading them.
#[tauri::command]
pub async fn mangapill_chapter_pages(path: String) -> Result<Value, String> {
    if !path.starts_with("/chapters/") {
        return Ok(json!({ "pages": [] }));
    }

    let url = format!("{MANGAPILL}{}", path.trim());
    let html = fetch_text(&url).await?;

    let img_regex =
        regex::Regex::new(r#"(?is)data-src="(https://[^"]+\.(?:jpg|jpeg|png|webp)[^"]*)""#)
            .unwrap();
    let pages: Vec<String> = img_regex
        .captures_iter(&html)
        .filter_map(|capture| capture.get(1).map(|m| m.as_str().to_string()))
        .collect();

    Ok(json!({ "pages": pages }))
}

/// GET /api/manga/manga..., /api/manga/manga/{id}/feed and
/// /api/manga/at-home/server/{id} in the original Worker: an allowlisted
/// proxy in front of the public MangaDex API.
#[tauri::command]
pub async fn mangadex_request(path: String) -> Result<Value, String> {
    let clean = path.trim().to_string();
    let route = clean.split('?').next().unwrap_or("");

    // Allowed endpoints, mirroring the original Worker:
    //   /manga?...                  (search)
    //   /manga/{uuid}/feed?...      (chapter list)
    //   /at-home/server/{uuid}      (page server)
    if !mangadex_route_allowed(route) {
        return Err("Invalid MangaDex endpoint".to_string());
    }

    let url = format!("{MANGADEX_API}{clean}");
    fetch_json(&url, mangadex_client(), "application/json").await
}

fn is_uuid(value: &str) -> bool {
    let value = value.trim_matches('/');
    value.len() == 36 && value.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

fn mangadex_route_allowed(route: &str) -> bool {
    route == "/manga"
        || route
            .strip_prefix("/manga/")
            .and_then(|rest| rest.strip_suffix("/feed"))
            .map(is_uuid)
            .unwrap_or(false)
        || route
            .strip_prefix("/at-home/server/")
            .map(is_uuid)
            .unwrap_or(false)
}

/// Filler-episode lookup (same API the AniStream frontend called directly,
/// now with server-side slug fallbacks and no CORS round trip).
#[tauri::command]
pub async fn filler_list(title: String) -> Result<Value, String> {
    for slug in slug_candidates(&title) {
        let url = format!("{FILLER_API}/{slug}");
        if let Ok(data) = fetch_json(&url, desktop_client(), "application/json").await {
            if data.get("episodes").and_then(Value::as_array).is_some() {
                return Ok(data);
            }
        }
    }
    Err("No filler list found for this title".to_string())
}

/// Streams a manga page image so Referer-protected hosts render in the UI.
/// Registered in lib.rs as the `mangaimg://` protocol handler. Served from
/// the memory cache / disk cache when possible, so flipping pages and
/// revisiting chapters is instant.
pub async fn proxy_image(image_url: &str) -> Result<(Vec<u8>, String), String> {
    if !(image_url.starts_with("http://") || image_url.starts_with("https://")) {
        return Err("Only http(s) image URLs are allowed".to_string());
    }

    // 1. in-memory cache
    if let Some(cache_mutex) = IMAGE_MEMORY_CACHE.get() {
        if let Ok(guard) = cache_mutex.lock() {
            if let Some((bytes, content_type)) = guard.map.get(image_url) {
                return Ok((bytes.clone(), content_type.clone()));
            }
        }
    }

    // 2. disk cache
    if let Some(dir) = IMAGE_CACHE_DIR.get().and_then(Option::as_ref) {
        let (image_path, meta_path) = disk_cache_paths(dir, image_url);
        if let Ok(bytes) = std::fs::read(&image_path) {
            let mut content_type = std::fs::read_to_string(&meta_path).unwrap_or_default();
            if content_type.is_empty() {
                content_type = "image/jpeg".to_string();
            }
            remember_in_memory_cache(image_url, &bytes, &content_type);
            return Ok((bytes, content_type));
        }
    }

    // 3. network
    let client = desktop_client()?;
    let response = client
        .get(image_url)
        .header("Referer", "https://mangapill.com/")
        .header("Accept", "image/avif,image/webp,image/apng,image/*,*/*;q=0.8")
        .send()
        .await
        .map_err(|error| error.to_string())?;

    let status = response.status();
    if !status.is_success() {
        return Err(format!("HTTP {status}"));
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(';').next().unwrap_or("image/jpeg").to_string())
        .unwrap_or_else(|| "image/jpeg".to_string());
    let bytes = response
        .bytes()
        .await
        .map_err(|error| error.to_string())?
        .to_vec();

    if let Some(dir) = IMAGE_CACHE_DIR.get().and_then(Option::as_ref) {
        store_in_disk_cache(dir, image_url, &bytes, &content_type);
    }
    remember_in_memory_cache(image_url, &bytes, &content_type);

    Ok((bytes, content_type))
}

fn urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_candidates_match_anistream() {
        let slugs = slug_candidates("One Piece");
        assert_eq!(slugs[0], "one-piece");
        let aoa = slug_candidates("Attack on Titan: Season 2");
        assert!(aoa.contains(&"attack-on-titan-season-2".to_string()));
        assert!(aoa.contains(&"attack-titan".to_string()));
        let stripped = slug_candidates("Attack on Titan");
        assert!(stripped.contains(&"attack-titan".to_string()));
    }

    #[test]
    fn urlencoding_is_consistent() {
        assert_eq!(urlencode("one piece"), "one%20piece");
        assert_eq!(urlencode("abc123-_.~"), "abc123-_.~");
    }

    #[test]
    fn mangadex_allowlist_matches_worker() {
        let uuid = "a1c7c817-4e59-43b7-9365-09675a149a6f";
        assert!(mangadex_route_allowed("/manga"));
        assert!(mangadex_route_allowed(&format!("/manga/{uuid}/feed")));
        assert!(mangadex_route_allowed(&format!("/at-home/server/{uuid}")));
        assert!(!mangadex_route_allowed("/manga/not-a-uuid/feed"));
        assert!(!mangadex_route_allowed("/user/"));
        assert!(!mangadex_route_allowed("/manga/"));
        assert!(!mangadex_route_allowed("/at-home/server/not-a-uuid"));
    }
}
