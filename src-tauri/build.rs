use std::{env, fs, path::PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(
        env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR should be set by Cargo"),
    );
    let app_dir = manifest_dir
        .parent()
        .expect("src-tauri should be inside the app directory");
    let env_path = app_dir.join(".env");

    println!("cargo:rerun-if-changed={}", env_path.display());
    println!("cargo:rerun-if-env-changed=CINESTREAM_API_BASE");
    println!("cargo:rerun-if-env-changed=ANISTREAM_API_BASE");

    if env_path.exists() {
        dotenvy::from_path(&env_path)
            .unwrap_or_else(|error| panic!("Could not read {}: {error}", env_path.display()));
    }

    // Optional: when these are empty the app runs fully offline and keeps all
    // progress (watched, continue watching, library, history) in local storage.
    // Set them to a deployed worker URL to enable accounts and catalog sync.
    // - CINESTREAM_API_BASE: the cinestream-api Rust worker (accounts, watched,
    //   continue watching, library for movies & series).
    // - ANISTREAM_API_BASE: the AniStream JS worker (user_catalog +
    //   user_episode_progress tables — anime and manga watch history).
    let api_base = optional_url("CINESTREAM_API_BASE");
    let anistream_base = optional_url("ANISTREAM_API_BASE");
    // Loud build-time hints: an empty base silently disables accounts / sync,
    // which is the #1 cause of "the app doesn't save to my D1 database".
    if api_base.is_empty() {
        println!(
            "cargo:warning=CINESTREAM_API_BASE is not set - accounts and movie/series sync run in on-device (offline) mode."
        );
        println!(
            "cargo:warning=Set CINESTREAM_API_BASE in the build environment to your cinestream-api worker URL. In GitHub Actions, map the repository variable to this environment variable; for local builds, an untracked root .env file is optional."
        );
    }
    if anistream_base.is_empty() {
        println!(
            "cargo:warning=ANISTREAM_API_BASE is not set - anime/manga watch history will NOT sync to the AniStream D1 database."
        );
        println!(
            "cargo:warning=Set ANISTREAM_API_BASE in the build environment to your AniStream worker URL. In GitHub Actions, map the repository variable to this environment variable; for local builds, an untracked root .env file is optional."
        );
    }
    // Embed the bases into the crate itself (read via `option_env!` in
    // adblock.rs, which must never filter the app's own API requests).
    // Empty values are fine: adblock.rs skips them (offline mode).
    println!("cargo:rustc-env=CINESTREAM_API_BASE={api_base}");
    println!("cargo:rustc-env=ANISTREAM_API_BASE={anistream_base}");
    let frontend_config = serde_json::json!({
        "apiBase": api_base,
        "anistreamBase": anistream_base,
    });
    let config_path = app_dir.join("ui").join("config.js");
    fs::write(
        &config_path,
        format!("window.CINESTREAM_CONFIG = {frontend_config};\n"),
    )
    .unwrap_or_else(|error| panic!("Could not write {}: {error}", config_path.display()));

    // The Windows ad-block code shares WebView2 COM types with tauri/wry; a
    // `webview2-com` version drift makes every shared type incompatible and
    // produces ~35 cryptic compiler errors. Fail early with instructions.
    assert_webview2_com_pin();

    tauri_build::build()
}

/// Fails the build when the crate's `webview2-com` version diverges from the
/// one the tauri stack (wry / tauri / tauri-runtime-wry) links against. Both
/// must resolve to the same package version, or COM types cannot be shared.
fn assert_webview2_com_pin() {
    // The crates whose WebView2 COM types our `src/adblock.rs` consumes.
    const CONSUMERS: &[&str] = &["wry", "tauri", "tauri-runtime-wry"];
    const CRATE_NAME: &str = "cinestream-app";
    const DEP: &str = "webview2-com";

    let Ok(lock) = fs::read_to_string("Cargo.lock") else {
        return; // No lockfile yet (fresh checkout): nothing to verify.
    };

    // Parse the minimal subset of the TOML lock format we need: per package,
    // its name, its own version, and every `webview2-com[ <version>]`
    // dependency entry. Lock dependency lines look like ` "webview2-com
    // 0.38.2",` (the version suffix is only present when several versions of
    // that package exist in the graph, since it is needed to disambiguate).
    let mut packages: Vec<(String, String, Vec<Option<String>>)> = Vec::new();
    for block in lock.split("[[package]]").skip(1) {
        let mut name = None;
        let mut version = None;
        let mut deps = Vec::new();
        for line in block.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("name = \"") {
                name = Some(rest.trim_end_matches('"').to_string());
            } else if let Some(rest) = line.strip_prefix("version = \"") {
                version = Some(rest.trim_end_matches('"').to_string());
            } else if let Some(entry) = dep_entry(line, DEP) {
                deps.push(entry);
            }
        }
        if let Some(name) = name {
            packages.push((name, version.unwrap_or_default(), deps));
        }
    }

    // `webview2-com` package versions the graph actually resolved to.
    let present = packages
        .iter()
        .filter(|(name, _, _)| name == DEP)
        .map(|(_, version, _)| version.clone())
        .collect::<Vec<_>>();
    if present.len() <= 1 {
        return; // Single resolved version: nothing can mismatch.
    }

    // A package's `webview2-com` reference; `None` when absent, `Some(None)`
    // for a bare (unambiguous) reference.
    let referenced = |package: &str| -> Option<String> {
        packages
            .iter()
            .find(|(name, _, _)| name == package)
            .and_then(|(_, _, deps)| deps.iter().flatten().next().cloned())
    };
    let Some(ours) = referenced(CRATE_NAME) else {
        return; // Bare reference with several versions: let the compiler decide.
    };

    let mismatched = CONSUMERS
        .iter()
        .filter_map(|consumer| referenced(consumer).map(|version| (*consumer, version)))
        .filter(|(_, version)| *version != ours)
        .collect::<Vec<_>>();

    if mismatched.is_empty() {
        return;
    }

    let reported = mismatched
        .iter()
        .map(|(consumer, version)| format!("{consumer} links webview2-com {version}"))
        .collect::<Vec<_>>()
        .join(", ");

    panic!(
        "\n\
        CineStream build stopped early: `webview2-com` version drift detected.\n\n\
        This crate pins webview2-com {ours} (for the WebView2 ad-block code in\n\
        src/adblock.rs), but the Tauri stack resolved to another version:\n  {reported}\n\n\
        COM types from two crate versions cannot be mixed; building would fail\n\
        with dozens of PCWSTR / ICoreWebView2 / windows_result errors.\n\n\
        Fix: align the exact pins in [target.'cfg(windows)'.dependencies] of\n\
        Cargo.toml with the version the Tauri stack uses, e.g.\n\
            webview2-com = \"=<version>\"\n\
            windows = \"=<matching windows version>\"\n\
        Inspect the graph with: cargo tree -i webview2-com\n"
    );
}

/// Parses one lock dependency line. Returns `Some(version)` for a
/// `"webview2-com 0.38.2",` entry, `Some(None)` for the bare `"webview2-com",`
/// form, and `None` for anything else.
fn dep_entry(line: &str, dep: &str) -> Option<Option<String>> {
    let entry = line.trim().strip_prefix('"')?;
    let entry = entry
        .strip_suffix("\",")
        .or_else(|| entry.strip_suffix('"'))?;
    let mut parts = entry.split_whitespace();
    if parts.next() != Some(dep) {
        return None;
    }
    Some(parts.next().map(str::to_string))
}

fn optional_url(name: &str) -> String {
    let value = env::var(name).unwrap_or_default();
    let value = value.trim().trim_end_matches('/').to_string();

    if value.is_empty() {
        return value;
    }
    if !(value.starts_with("https://") || value.starts_with("http://")) {
        panic!("{name} must be an http:// or https:// URL (or left empty for offline mode).");
    }

    value
}
