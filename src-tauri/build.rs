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
    println!("cargo:rerun-if-env-changed=CINESTREAM_SHARE_BASE");

    if env_path.exists() {
        dotenvy::from_path(&env_path)
            .unwrap_or_else(|error| panic!("Could not read {}: {error}", env_path.display()));
    }

    // Optional: when these are empty the app runs fully offline and keeps all
    // progress (watched, continue watching, library, history) in local storage.
    // Set them to a deployed cinestream-api worker URL to enable accounts and
    // Watch Together.
    let api_base = optional_url("CINESTREAM_API_BASE");
    let share_base = optional_url("CINESTREAM_SHARE_BASE");
    println!("cargo:rustc-env=CINESTREAM_API_BASE={api_base}");
    let frontend_config = serde_json::json!({
        "apiBase": api_base,
        "shareBase": share_base,
    });
    let config_path = app_dir.join("ui").join("config.js");
    fs::write(
        &config_path,
        format!("window.CINESTREAM_CONFIG = {frontend_config};\n"),
    )
    .unwrap_or_else(|error| panic!("Could not write {}: {error}", config_path.display()));

    tauri_build::build()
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
