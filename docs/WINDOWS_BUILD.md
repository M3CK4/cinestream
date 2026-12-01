# Windows build troubleshooting

Two failure modes hit this project on Windows. Both are explained here with
their fixes — neither is a bug in the CineStream source itself.

---

## 1. ~35 errors in `src/adblock.rs`: `PCWSTR: Param<PCWSTR, CopyType>` is not
satisfied / ``?` couldn't convert the error to `windows::windows_core::Error` /
no method named `cast` / "there are multiple different versions of crate
`windows_result` in the dependency graph"

**Root cause — version drift, not a code bug.** The ad-block code shares
WebView2 COM types (`ICoreWebView2`, `PCWSTR`, `HRESULT`-based `Error`, …)
with the Tauri stack. Those types come from *crate versions*, and the Rust
compiler treats two versions of the same crate as two unrelated types. When
`Cargo.toml` pins one version (e.g. `webview2-com 0.39.1` → `windows 0.62.2`)
while `wry` / `tauri` / `tauri-runtime-wry` link another (`webview2-com
0.38.2` → `windows 0.61.3`), every single line that passes a COM type across
the boundary fails — producing that wall of 35 errors.

**The fix (already applied in this repo):**

```toml
# src-tauri/Cargo.toml
[target.'cfg(windows)'.dependencies]
webview2-com = "=0.38.2"                                   # exact pin
windows = { version = "=0.61.3", features = ["Win32_Foundation", "Win32_System_Com", "Win32_UI_Shell", "Win32_UI_WindowsAndMessaging"] }
```

The `=` pins keep exactly one copy of each crate in the dependency graph
(matching tauri 2.11.x / wry 0.55.x), so the types unify again and
`src/adblock.rs` compiles unchanged.

**Guard against recurrence:** `src-tauri/build.rs` now parses `Cargo.lock`
and *fails the build with one clear message* if a future dependency update
(`cargo update`, a tauri version bump) reintroduces the drift — instead of 35
cryptic errors:

```
CineStream build stopped early: `webview2-com` version drift detected.
This crate pins webview2-com 0.38.2 ..., but the Tauri stack resolved to another version:
  wry links webview2-com 0.39.1, ...
Fix: align the exact pins in [target.'cfg(windows)'.dependencies] of Cargo.toml ...
```

If that message ever appears, run `cargo tree -i webview2-com` to see which
version the stack wants, and move both `webview2-com` **and** `windows` pins
to that version.

After changing pins, run `cargo check` once so `Cargo.lock` re-resolves, and
restart rust-analyzer in VS Code (`Ctrl+Shift+P` → *rust-analyzer: Restart
server*) — the error list in the editor is cached until then.

---

## 2. `muda 0.19.3` fails with `exit code: 0xc0000006 (STATUS_IN_PAGE_ERROR)`

This is a **Windows-native crash while the compiler reads muda's source from
disk — not a Rust error and not related to any source file.** It means an
memory-mapped file read failed mid-compile. In practice it is caused by one
of:

1. **Corrupted cargo registry cache** (most common, especially after a disk
   filled up or a build was killed):
   ```powershell
   Remove-Item -Recurse -Force "$env:USERPROFILE\.cargo\registry\cache"
   Remove-Item -Recurse -Force "$env:USERPROFILE\.cargo\registry\src"
   cargo clean
   cargo tauri build
   ```
2. **Antivirus (Defender or third-party) scanning compiler intermediates** and
   locking files. Exclude the project folder *and* `%USERPROFILE%\.cargo`
   from real-time scanning, or at least add the exclusion and retry.
3. **Disk problems** — check `d:` (project) and `c:` (cargo home) with
   `chkdsk`, and confirm both have enough free space (the build needs ~5 GB).
4. **Memory pressure / failing RAM** — close other apps, retry; if it
   reproduces on different files each time, run a Windows Memory Diagnostic.

It reproduces on a *different crate each run* → environmental. On the same
crate every time after a cache wipe → check the disk. The project's own
dependency graph compiles this crate fine (it is a plain Tauri dependency).
