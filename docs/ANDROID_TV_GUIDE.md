# CineStream for Android TV & Android

CineStream ships as a Tauri 2 app, and Tauri 2 builds Android packages from the
same Rust core and the same `ui/index.html`. Everything that makes it a TV app
is already wired up:

- **Leanback launcher** — the app appears on the Android TV / Google TV home
  screen with a proper 320x180 banner (`src-tauri/gen-assets/banner.png`).
- **Touchscreen not required** — the remote's D-pad drives the whole UI.
- **D-pad focus engine** (`ui/index.html`, "ANDROID / ANDROID TV SUPPORT"
  block) — every card, button, chip, episode and tab becomes focusable, shows
  a red focus ring (hover styles are mirrored onto `:focus`), Enter /
  D-pad-center activates it, and the focused item is scrolled into view.
- **Hardware BACK** — BACK walks the in-app navigation stack
  (burger menu -> manga reader -> details -> browse) instead of instantly
  closing the app. At the top level Android backgrounds the app, as expected.
- **Desktop chrome disabled on Android** — minimize / maximize / close buttons
  and the drag strip are hidden; the phone/TV gets the full window.
- **No forced orientation** — the activity no longer locks to landscape.
  TVs are physically landscape anyway; phones rotate freely and always get
  the vertical phone layout (burger menu) at any width. The previous forced
  landscape made phone WebViews ~800 CSS px wide, which pushed them past the
  700 px breakpoint and rendered the desktop header on phones.

## Remote types (all supported)

| Remote | How it works |
| --- | --- |
| **Plain D-pad remote** (arrows + OK + BACK) | The focus engine moves a visible red ring; OK/Enter activates. If the WebView ever leaves focus on the page body (after a view change), the next arrow key jumps to the first card automatically, so the remote never feels dead. |
| **Air-mouse / pointer remote** (e.g. TCL's pointer wand, G20s-style gyroscope remotes) | Moves the system pointer like a mouse. WebViews on TVs often report `hover: none`, which would suppress every hover affordance — CineStream installs `body.tv` hover fallbacks so cards lift, buttons light up and the pointer cursor has visible feedback. Clicks activate exactly like on desktop. |
| **Hybrid remotes** (pointer + keyboard, e.g. Wechip/Logitech-style) | Both input paths work simultaneously; the D-pad ring appears as soon as a key is pressed, pointer hover works meanwhile. |
| **Touch remote / touchpad remote** (older Sony, NVIDIA SHIELD remote gestures) | Touch events act like pointer taps; all click targets are at least 36 px tall. |

Modals (random picker, watch history, login) move focus into themselves when
opened on a TV, so pressing OK immediately acts on the right element. The
hardware BACK button closes the burger menu first, then overlays, then walks
the navigation stack.

## Release APKs

| File | Devices |
| --- | --- |
| `CineStream-<version>-arm64.apk` | Most TCL / Google TVs from ~2019 onwards, modern phones |
| `CineStream-<version>-armv7.apk` | Older Android TV models / TV sticks (2016-2019 era, 32-bit) |

GitHub releases contain signed APKs for both ABIs. The signing keystore is
provided through repository Actions secrets and must never be committed. A
change of signing key requires uninstalling previously installed sideloaded
builds before installing the new APK.

## Install on a TCL Android TV / Google TV

1. Copy the APK onto a USB stick (FAT32/NTFS both work) or download it on the
   TV's built-in browser.
2. On the TV: **Settings -> Device Preferences -> Security & Restrictions ->
   Unknown sources** — allow the file manager you are about to use.
   (Google TV: same path under *Settings -> Apps -> Security & Restrictions*.)
3. Open a file manager. TCL ships one; otherwise install
   "Send files to TV" or "FX File Explorer" from the Play Store (both work
   with the remote).
4. Select the APK, confirm, open. CineStream appears on the home screen's
   *Apps* row (and in *Settings -> Apps -> See all apps*).
5. Optional but nice: install "Send files to TV" on the TV **and** on your PC
   to push new APK versions over Wi-Fi without a USB stick.

## Install on an Android phone / tablet

Just open `CineStream-0.4.0-arm64.apk` on the device (arm64 covers every phone
from ~2015 onwards), accept the "install unknown apps" prompt for the browser
or file manager you used, and install. The layout is touch-friendly and
vertical: the burger menu (top-left) holds content mode, random pick, watch
history, library and login/register; the desktop window controls are hidden
automatically.

## Build it yourself (Windows)

`android/build-android.ps1` does the whole pipeline. Prerequisites:

1. **Rust** (you already have it) plus the Android targets:
   ```powershell
   rustup target add aarch64-linux-android armv7-linux-androideabi
   ```
2. **Tauri CLI 2**:
   ```powershell
   cargo install tauri-cli --version "^2"
   ```
3. **JDK 17+** — e.g. the one bundled with Android Studio.
4. **Android SDK + NDK** — easiest via [Android Studio]. In SDK Manager >
   SDK Tools, install **Android SDK Build-Tools** and **NDK (Side by side)**.
   `NDK_HOME` must point to the installed NDK version folder
   (for example `...\Android\Sdk\ndk\27.2.12479018`), not the `ndk` parent.
   The SDK also works from the command line tools alone.
5. Environment variables (the script checks them):
   ```powershell
   [Environment]::SetEnvironmentVariable("ANDROID_HOME", "$env:LOCALAPPDATA\Android\Sdk", "User")
   [Environment]::SetEnvironmentVariable("NDK_HOME",      "$env:LOCALAPPDATA\Android\Sdk\ndk\27.2.12479018", "User")
   [Environment]::SetEnvironmentVariable("JAVA_HOME",     "C:\Program Files\Android\Android Studio\jbr", "User")
   ```

Then, from the repository root, launch the build with:

```powershell
.\android\build-android.cmd                         # both ABIs, signed; keeps the window open
.\android\build-android.cmd -Targets aarch64
.\android\build-android.cmd -Targets armv7 -NoSign
```

For a signed local build, set `ANDROID_KEYSTORE_PATH`,
`ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, and `ANDROID_KEY_PASSWORD`
in the current PowerShell session. Keep the keystore outside the repository;
unsigned local builds can use `-NoSign`.

The `.cmd` launcher uses a process-scoped execution-policy bypass for this
local script and leaves PowerShell open so startup/build errors stay visible.
If running from an already-open PowerShell terminal, you can invoke the script
directly with `.\android\build-android.ps1`.

What the script does:

1. Verifies `cargo`, `rustup targets`, `ANDROID_HOME`, `NDK_HOME`, `JAVA_HOME`.
2. Runs `cargo tauri android init` the first time (generates `src-tauri/gen/android`).
3. Patches `AndroidManifest.xml` for TV (banner, touchscreen-optional) and
   copies the banner into `res/drawable-xhdpi/` (it also strips any stale
   `android:screenOrientation` so phones are never landscape-locked).
4. Runs `cargo tauri android build --apk --target ...`.
5. Writes unsigned APKs when `-NoSign` is used; otherwise zip-aligns and signs
   them with the keystore configured through environment variables, writing
   `CineStream-<version>-<abi>.apk` into `android-apk/`.

The equivalent manual steps are the same commands; `android/patch_android_tv.py`
is the Python twin of the manifest patch if you prefer.

## Remote-control behaviour

| Key | Action |
| --- | --- |
| Arrows / D-pad | Move focus between cards, buttons, tabs |
| Enter / D-pad-center | Open / activate the focused item |
| Back | Go up one level (reader -> details -> browse); at the top level backgrounds the app |
| Inside a manga chapter | Arrows / D-pad flip pages (already supported) |

Notes:

- Text search on TV opens the on-screen keyboard only if the TV provides one
  (TCL keyboards ship with Google TV; on older Android TV it may be missing).
  Everything else is fully remote-operable.
- If the TV's WebView is old, video server quality varies just like on desktop
  - use the Server buttons to switch.

## Debugging over Wi-Fi

```powershell
adb connect <TV-IP>:5555          # some TCLs need "Network ADB" enabled first
adb logcat | Select-String tauri  # Rust panics / WebView console
```

Chrome can inspect the WebView remotely: `chrome://inspect` on your PC shows
the CineStream WebView once the TV is connected via adb.

## Offline mode & accounts

`build.rs` compiles `CINESTREAM_API_BASE` / `ANISTREAM_API_BASE` from `.env`
(or leaves them empty). With no `.env`, the Android build runs fully offline
and **Login / Register still work**: accounts are stored in a local database
(`accounts.json` in the app's private data directory, salted + iterated
SHA-256 passwords, 30-day sessions). Each account keeps its own history,
library and anime catalog on the device; the "Guest" profile remains available
without logging in, and the first login migrates its data. Set `.env` next to
`src-tauri` before building to use a hosted backend instead.
