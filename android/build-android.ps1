# CineStream - build for Android / Android TV (TCL & others)
#
# Usage (from the repository root; paths are resolved relative to this file):
#   .\android\build-android.cmd                    # both ABIs, signed; keeps window open
#   .\android\build-android.cmd -Targets aarch64   # modern TVs & phones only
#   .\android\build-android.cmd -Targets armv7     # older 32-bit TVs
#   .\android\build-android.cmd -NoSign            # skip zipalign/signing
#   .\android\build-android.ps1 -NoPause            # suitable for CI
#
# Prerequisites: see docs/ANDROID_TV_GUIDE.md (Rust + targets, JDK 17+,
# Android SDK + NDK, ANDROID_HOME / NDK_HOME / JAVA_HOME env vars).
[CmdletBinding()]
param(
    [ValidateSet("aarch64", "armv7", "both")]
    [string]$Targets = "both",
    [switch]$NoSign,
    [switch]$NoPause
)

trap {
    Write-Host "`nERROR: $_" -ForegroundColor Red
    if ($_.ScriptStackTrace) {
        Write-Host $_.ScriptStackTrace -ForegroundColor DarkGray
    }
    if ($NoPause) { exit 1 }
    Read-Host -Prompt "Press Enter to close"
    break
}

$ErrorActionPreference = "Stop"

# ---- locate the project ------------------------------------------------------
$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$srcTauri  = Join-Path (Split-Path -Parent $scriptDir) "src-tauri"
if (-not (Test-Path (Join-Path $srcTauri "tauri.conf.json"))) {
    $srcTauri = Read-Host "Path to the src-tauri folder (containing tauri.conf.json)"
}
Set-Location $srcTauri
Write-Host "== CineStream Android build in $srcTauri =="

function Fail($msg) { throw $msg }
function Have($cmd) { [bool](Get-Command $cmd -ErrorAction SilentlyContinue) }

# ---- environment checks ------------------------------------------------------
if (-not (Have cargo))    { Fail "cargo not found. Install Rust: https://rustup.rs" }
if (-not (Have rustup))   { Fail "rustup not found." }
cargo tauri --version
if ($LASTEXITCODE -ne 0) { Fail "Tauri CLI not found. Install it with: cargo install tauri-cli --version `"^2`"" }
if (-not $env:ANDROID_HOME) { Fail "ANDROID_HOME is not set (e.g. %LOCALAPPDATA%\Android\Sdk)" }
$ndkRoot = Join-Path $env:ANDROID_HOME "ndk"
$ndkCandidates = @()
if ($env:NDK_HOME) { $ndkCandidates += $env:NDK_HOME }
if (Test-Path $ndkRoot) {
    $ndkCandidates += Get-ChildItem $ndkRoot -Directory |
        Sort-Object Name -Descending |
        ForEach-Object { $_.FullName }
}
$validNdk = $ndkCandidates |
    Where-Object { Test-Path (Join-Path $_ "toolchains\llvm\prebuilt\windows-x86_64\bin\clang.exe") } |
    Select-Object -First 1
if (-not $validNdk) {
    $configuredNdk = if ($env:NDK_HOME) { " NDK_HOME currently points to '$env:NDK_HOME'." } else { "" }
    Fail "No valid Android NDK found.$configuredNdk Install 'NDK (Side by side)' in Android Studio > Tools > SDK Manager > SDK Tools, then set NDK_HOME to its version folder under '$ndkRoot' (not the ndk parent folder)."
}
if ($env:NDK_HOME -ne $validNdk) {
    $env:NDK_HOME = $validNdk
    Write-Host "NDK_HOME set to valid NDK: $env:NDK_HOME"
}
if (-not $env:JAVA_HOME)  { Fail "JAVA_HOME is not set (JDK 17+; Android Studio's jbr works)" }
if (-not (Test-Path (Join-Path $env:JAVA_HOME "bin\java.exe"))) { Fail "JAVA_HOME does not contain bin\java.exe" }

# ---- Rust targets ------------------------------------------------------------
$haveTargets = (rustup target list --installed | Out-String)
$need = @()
if ($haveTargets -notmatch "aarch64-linux-android")    { $need += "aarch64-linux-android" }
if ($haveTargets -notmatch "armv7-linux-androideabi")  { $need += "armv7-linux-androideabi" }
if ($need.Count -gt 0) {
    Write-Host "Installing missing Rust targets: $($need -join ', ')"
    rustup target add $need
}

# ---- generate the Android shell project (first run only) ---------------------
if (-not (Test-Path (Join-Path $srcTauri "gen\android\gradlew"))) {
    Write-Host "== Running 'cargo tauri android init' (first run) =="
    cargo tauri android init
    if ($LASTEXITCODE -ne 0) { Fail "cargo tauri android init failed" }
}

# ---- TV patch: banner + manifest (idempotent) --------------------------------
Write-Host "== Patching Android project for TV =="
$resDir    = Join-Path $srcTauri "gen\android\app\src\main\res"
$manifest  = Join-Path $srcTauri "gen\android\app\src\main\AndroidManifest.xml"
$bannerSrc = Join-Path $srcTauri "gen-assets\banner.png"
$bannerDst = Join-Path $resDir "drawable-xhdpi\banner.png"
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $bannerDst) | Out-Null
Copy-Item -Force $bannerSrc $bannerDst

$xml = Get-Content $manifest -Raw
if ($xml -notmatch "android:banner") {
    $xml = $xml -replace "<application\b", "<application`n        android:banner=`"@drawable/banner`""
}
if ($xml -notmatch "android.hardware.touchscreen") {
    $xml = $xml -replace "(<uses-feature android:name=`"android\.software\.leanback`")",
                         "<uses-feature android:name=`"android.hardware.touchscreen`" android:required=`"false`" />`$1"
}
# No forced orientation: phones must rotate (vertical phone layout with the
# burger menu); Android TV is physically landscape anyway. A forced landscape
# here made phones render the desktop header. Strip any stale attribute.
if ($xml -match "android:screenOrientation") {
    $xml = $xml -replace "\r?\n\s*android:screenOrientation=`"[^`"]*`"", ""
}
Set-Content -Path $manifest -Value $xml -Encoding UTF8
Write-Host "manifest patched, banner copied"

# ---- generated Gradle Rust task ---------------------------------------------
# Tauri Android projects remember how the CLI was invoked when generated.
# If they were initialized through an npm wrapper, the generated Rust task
# can incorrectly call Node with a stale .npm-global/tauri path.
# Normalize it to invoke the Cargo Tauri CLI instead.
$buildTask = Join-Path $srcTauri "gen\android\buildSrc\src\main\java\com\cinestream\app\kotlin\BuildTask.kt"
if (Test-Path $buildTask) {
    $taskSource = Get-Content $buildTask -Raw
    $taskSource = $taskSource.Replace('val executable = """node""";', 'val executable = """cargo""";')
    $taskSource = $taskSource.Replace(
        'val args = listOf("../../../../.npm-global/bin/tauri", "android", "android-studio-script");',
        'val args = listOf("tauri", "android", "android-studio-script");'
    )
    Set-Content -Path $buildTask -Value $taskSource -Encoding UTF8
    Write-Host "generated Gradle Rust task configured for cargo tauri"
}

# The Rustls Android AAR is published under the org.rustls Maven group.
$appBuildGradle = Join-Path $srcTauri "gen\android\app\build.gradle.kts"
if (Test-Path $appBuildGradle) {
    $appBuildSource = Get-Content $appBuildGradle -Raw
    $appBuildSource = $appBuildSource.Replace(
        'implementation("rustls:rustls-platform-verifier:$rustlsPlatformVerifierVersion")',
        'implementation("org.rustls:rustls-platform-verifier:$rustlsPlatformVerifierVersion")'
    )
    Set-Content -Path $appBuildGradle -Value $appBuildSource -Encoding UTF8
    Write-Host "Android Rustls dependency configured with its published Maven group"
}

# Rustls calls this Android verifier through JNI, so R8 cannot see its usage.
$proguardRules = Join-Path $srcTauri "gen\android\app\proguard-rules.pro"
$verifierKeepRule = "-keep, includedescriptorclasses class org.rustls.platformverifier.** { *; }"
if (Test-Path $proguardRules) {
    $proguardSource = Get-Content $proguardRules -Raw
    if ($proguardSource -notmatch [regex]::Escape($verifierKeepRule)) {
        Set-Content -Path $proguardRules -Value ($proguardSource.TrimEnd() + "`r`n`r`n" + $verifierKeepRule) -Encoding UTF8
    }
} else {
    Set-Content -Path $proguardRules -Value $verifierKeepRule -Encoding UTF8
}
Write-Host "Rustls Android verifier classes preserved for JNI"

# ---- sdk.dir for gradle ------------------------------------------------------
$localProps = Join-Path $srcTauri "gen\android\local.properties"
if (-not (Test-Path $localProps)) {
    Set-Content $localProps ("sdk.dir=" + ($env:ANDROID_HOME -replace "\\", "\\"))
}

# ---- build --------------------------------------------------------------------
$targetList = if ($Targets -eq "both") { @("aarch64", "armv7") } else { @($Targets) }
$apkDir     = Join-Path $srcTauri "gen\android\app\build\outputs\apk\universal\release"
$outDir     = Join-Path (Split-Path -Parent $srcTauri) "android-apk"
New-Item -ItemType Directory -Force -Path $outDir | Out-Null

$version = (Get-Content (Join-Path $srcTauri "tauri.conf.json") -Raw | ConvertFrom-Json).version

foreach ($t in $targetList) {
    Write-Host "== Building APK for $t =="
    cargo tauri android build --apk --target $t
    if ($LASTEXITCODE -ne 0) { Fail "tauri android build --target $t failed" }

    $abi     = if ($t -eq "aarch64") { "arm64" } else { "armv7" }
    $unsigned = Join-Path $apkDir "app-universal-release-unsigned.apk"
    $final    = Join-Path $outDir "CineStream-$version-$abi.apk"

    if ($NoSign) {
        Copy-Item -Force $unsigned $final
    } else {
        $ks = $env:ANDROID_KEYSTORE_PATH
        if (-not $ks -or -not (Test-Path $ks)) { Fail "Set ANDROID_KEYSTORE_PATH to your release keystore file." }
        foreach ($name in @("ANDROID_KEYSTORE_PASSWORD", "ANDROID_KEY_PASSWORD", "ANDROID_KEY_ALIAS")) {
            if (-not [Environment]::GetEnvironmentVariable($name)) { Fail "Set $name before signing Android APKs." }
        }
        $buildTools = Join-Path $env:ANDROID_HOME "build-tools"
        $bt = (Get-ChildItem $buildTools | Sort-Object Name -Descending | Select-Object -First 1).FullName
        $aligned = Join-Path $env:TEMP "cinestream-$abi-aligned.apk"
        & (Join-Path $bt "zipalign.exe") -f -p 4 $unsigned $aligned
        if ($LASTEXITCODE -ne 0) { Fail "zipalign failed for $final" }
        & (Join-Path $bt "apksigner.bat") sign --ks $ks --ks-key-alias $env:ANDROID_KEY_ALIAS `
            --ks-pass env:ANDROID_KEYSTORE_PASSWORD --key-pass env:ANDROID_KEY_PASSWORD --out $final $aligned
        if ($LASTEXITCODE -ne 0) { Fail "signing failed for $final" }
        & (Join-Path $bt "apksigner.bat") verify $final
        if ($LASTEXITCODE -ne 0) { Fail "signing failed for $final" }
    }
    Write-Host "OK -> $final" -ForegroundColor Green
}

Write-Host ""
Write-Host "Done. Install on your TCL: Settings -> Device Preferences -> Security &"
Write-Host "Restrictions -> allow Unknown sources, then open the APK from a file manager."
Write-Host "See docs/ANDROID_TV_GUIDE.md for details."
if (-not $NoPause) { Read-Host -Prompt "Press Enter to exit" }
