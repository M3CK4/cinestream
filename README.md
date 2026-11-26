# CineStream in Rust

Two pieces, in one folder next to each other:

```
cinestream-api/   Rust backend (Cloudflare Worker + your existing D1 database)
cinestream-app/   Tauri 2 app: desktop + Android, wraps the UI in ui/index.html
```

Your D1 database, tables and user accounts are reused unchanged
(same `database_id` in `cinestream-api/wrangler.toml`).

## 1. What to install

You already have Rust and Android Studio. You still need:

| Tool | Why | How |
|---|---|---|
| Rust wasm target | Rust backend compiles to WebAssembly | `rustup target add wasm32-unknown-unknown` |
| Node.js (LTS) | Provides `npx wrangler` | nodejs.org |
| Wrangler | Deploys the worker, runs D1 | `npm i -g wrangler`, then `wrangler login` |
| worker-build | Builds the Rust worker | `cargo install worker-build` |
| Tauri CLI | Builds the app and the Android project | `cargo install tauri-cli --version "^2"` |
| Android Rust targets | Cross-compile for phones | `rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android` |
| Android SDK + NDK | In Android Studio: Settings > SDK Manager > SDK Tools: *Android SDK Platform-Tools*, *NDK (Side by side)*, *Android SDK Command-line Tools* | Android Studio |
| JDK 17 | Android Gradle build (Android Studio's bundled JBR works) | set `JAVA_HOME` to it |

Environment variables (Windows PowerShell example, adjust the paths):

```
setx ANDROID_HOME "$env:LOCALAPPDATA\Android\Sdk"
setx NDK_HOME "$env:LOCALAPPDATA\Android\Sdk\ndk\<version-you-installed>"
setx JAVA_HOME "C:\Program Files\Android\Android Studio\jbr"
```

Windows only: Tauri also needs the Microsoft C++ Build Tools and WebView2
(already present on Windows 11). Reopen your terminal after setting variables.

## 2. Deploy the Rust backend

```
cd cinestream-api
npx wrangler dev          # local test (uses a local D1 copy)
npx wrangler deploy       # deploy for real
```

`wrangler deploy` prints a URL like `https://cinestream-api.<you>.workers.dev`.

The first build compiles a lot of crates and can take a few minutes. I could not
compile it in my sandbox (no access to the wasm toolchain), so expect to fix a
small compiler error or two on the first `cargo build`. If one appears, paste it
to me and I'll fix it.

Your old `cinestream` worker can stay deployed. It still serves the website, and
both workers share the same database. Keep it if you want the web version.

### What changed vs worker.js
- Login uses `Authorization: Bearer <token>` instead of a cookie (cookies are
  unreliable inside an Android webview). The token is saved in the app's storage.
- CORS is enabled so the app can call the API from its own origin.
- Password hashes are byte-compatible, so existing users can still log in.

## 3. Set the app's URLs

From `cinestream-app`, copy `.env.example` to `.env` and set:

- `CINESTREAM_API_BASE`: the Rust worker URL from step 2
- `CINESTREAM_SHARE_BASE`: your existing website URL (used for Watch Together invite links)

The build generates `ui/config.js` from these values. Both `.env` and the
generated config are ignored by Git. These URLs are public endpoints, not
credentials; values embedded in an installed app can still be inspected.

## 4. Run the app

```
cd cinestream-app/src-tauri
cargo tauri icon path/to/any-square-logo.png   # generates the required icons
cargo tauri dev                                 # desktop window
```

## External captions

Open a movie or series and use **Download Captions** beside the server buttons.
Sign in, then add your own OpenSubtitles API key from
<https://www.opensubtitles.com/en/consumers> in the profile menu. The key is
saved locally for the signed-in profile in this browser; it is not uploaded to
CineStream.
Select a language (Macedonian is selected by default), then search the current
movie/episode or add captions for all released episodes. Series episodes are
processed one at a time and stop if the account's download limit is reached.

The app requests WebVTT download links from OpenSubtitles, verifies that each
response contains valid timed VTT or SRT captions, then passes the file to
**Server 1** using Vidlink's `sub_file` and `sub_label` parameters.
SRT and VTT served as `text/plain` are passed through for testing, though Vidlink
may require VTT with a `text/vtt` content type. The app cannot change the
provider's response headers. Links are cached locally for 150 minutes to avoid
repeat downloads. Availability and download limits depend on the OpenSubtitles
account and subtitle uploads. Server 2 remains unchanged.

## Ad and popup blocking

The app uses Brave's Rust `adblock` engine with EasyList and EasyPrivacy, fetched
from their official endpoints at startup. A small built-in domain-rule set stays
active if the lists cannot be downloaded. The lists are not persisted locally,
so offline launches use only that fallback. Filter-list attribution and license
terms are documented by the [EasyList authors](https://easylist.to/pages/licence.html).

Windows uses WebView2's native request hook. Other targets use the same matcher
for JavaScript `fetch` and asynchronous XHR requests, and deny popup windows
where Tauri supports that hook. Tauri does not expose a uniform native hook for
all WebView requests: arbitrary image, stylesheet, media, and iframe requests
may not be intercepted on macOS, Linux, Android, or iOS. Popup enforcement on
mobile also relies on the injected JavaScript guard. CineStream's TMDB and
backend API requests bypass filtering to keep app data loading responsive.

## 5. Android

```
cd cinestream-app/src-tauri
cargo tauri android init      # generates the Android Studio project (once)
cargo tauri android dev       # run on a connected phone or emulator
cargo tauri android build --apk   # release APK (needs a signing key to install outside dev)
```

Enable USB debugging on the phone, or create an emulator in Android Studio
(Device Manager). To install a release APK directly, sign it: Tauri's docs
("Android Code Signing") show the keystore setup. Google Play additionally needs a
developer account (one-time fee).

## 6. Desktop updates and GitHub releases

The desktop app checks for updates after startup and asks before installing one.
The release workflow in `.github/workflows/release.yml` builds Windows, macOS,
and Linux installers when you push a version tag. The GitHub repository should
contain this `cinestream-app` directory as its root; the API worker can remain
separate and does not need to be published in the app repository.

Before the first release:

1. Create a GitHub repository for this app. A public repository makes release
   downloads straightforward. With this workflow's unauthenticated GitHub
   Releases endpoint, the repository and release assets need to be public;
   private releases require authenticated hosting/configuration.
2. Generate an updater signing key with
   `cargo tauri signer generate -w "$env:USERPROFILE\.tauri\cinestream.key"`
   in PowerShell. Keep the private key safe and never commit it. Put the public
   key's contents in `src-tauri/tauri.conf.json` in place of
   `REPLACE_WITH_TAURI_SIGNER_PUBLIC_KEY`.
3. Replace `OWNER/REPOSITORY` in the updater endpoint in
   `src-tauri/tauri.conf.json` with the GitHub owner and repository name.
4. Add repository Actions variables named `CINESTREAM_API_BASE` and
   `CINESTREAM_SHARE_BASE` with the same URLs as your local `.env`.
5. Add repository Actions secrets named `TAURI_SIGNING_PRIVATE_KEY` (the
   private key contents) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (the
   password, or an empty value if you generated an unencrypted key).
6. Bump the version in `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`,
   then push a matching tag such as `v0.1.1`. The workflow creates the release
   and its updater manifest.

The signing private key belongs in GitHub Actions secrets, not `.env`.
`CINESTREAM_API_BASE` and `CINESTREAM_SHARE_BASE` are public service URLs, not
credentials. The TMDB key used by the bundled frontend is visible to anyone
who installs or inspects the app; `.env` would not hide it in a
compiled/distributed frontend. Rotate that key if it has been published, and
proxy TMDB requests through the worker before treating it as confidential.

## Known limits to check on a phone

- **Embedded players** (vidlink / vidsrc) are iframes. Some embeds refuse to play
  inside a webview, or open popups. Test them early.
- **Watch Together** invite links open in a browser, not the app. In the app, use
  the *Join Room* tab and type the code instead.
- **Your TMDB key** is inside `index.html`, so anyone can extract it from the APK.
  It is free to rotate, but consider proxying TMDB calls through the worker.
- The UI is still HTML/JS running in a webview. The Rust part is the backend and
  the app shell. Rewriting the UI itself in Rust (Leptos or Dioxus) is a separate,
  large step that I'd only do after this version works.
