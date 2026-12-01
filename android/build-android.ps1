# CineStream - build for Android / Android TV (TCL & others)
#
# Usage (from anywhere; paths are resolved relative to this file):
#   .\android\build-android.ps1                    # build both ABIs, signed
#   .\android\build-android.ps1 -Targets aarch64   # modern TVs & phones only
#   .\android\build-android.ps1 -Targets armv7     # older 32-bit TVs
#   .\android\build-android.ps1 -NoSign            # skip zipalign/signing
#
# Prerequisites: see docs/ANDROID_TV_GUIDE.md (Rust + targets, JDK 17+,
# Android SDK + NDK, ANDROID_HOME / NDK_HOME / JAVA_HOME env vars).
[CmdletBinding()]
param(
    [ValidateSet("aarch64", "armv7", "both")]
    [string]$Targets = "both",
    [switch]$NoSign
)

$ErrorActionPreference = "Stop"

# ---- locate the project ------------------------------------------------------
$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$srcTauri  = Join-Path (Split-Path -Parent (Split-Path -Parent $scriptDir)) "src-tauri"
if (-not (Test-Path (Join-Path $srcTauri "tauri.conf.json"))) {
    $srcTauri = Read-Host "Path to the src-tauri folder (containing tauri.conf.json)"
}
Set-Location $srcTauri
Write-Host "== CineStream Android build in $srcTauri =="

function Fail($msg) { Write-Host "ERROR: $msg" -ForegroundColor Red; exit 1 }
function Have($cmd) { [bool](Get-Command $cmd -ErrorAction SilentlyContinue) }

# ---- environment checks ------------------------------------------------------
if (-not (Have cargo))    { Fail "cargo not found. Install Rust: https://rustup.rs" }
if (-not (Have rustup))   { Fail "rustup not found." }
if (-not $env:ANDROID_HOME) { Fail "ANDROID_HOME is not set (e.g. %LOCALAPPDATA%\Android\Sdk)" }
if (-not $env:NDK_HOME)   {
    $ndkDir = Join-Path $env:ANDROID_HOME "ndk"
    if (Test-Path $ndkDir) {
        $latest = Get-ChildItem $ndkDir | Sort-Object Name -Descending | Select-Object -First 1
        $env:NDK_HOME = $latest.FullName
        Write-Host "NDK_HOME inferred: $env:NDK_HOME"
    } else { Fail "NDK_HOME is not set and no NDK found under $ndkDir" }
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
    Write-Host "== Running 'tauri android init' (first run) =="
    tauri android init
    if ($LASTEXITCODE -ne 0) { Fail "tauri android init failed" }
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
if ($xml -notmatch "android:screenOrientation") {
    $xml = $xml -replace "(\r?\n\s*android:exported=`"true`")", "`$1`n            android:screenOrientation=`"landscape`""
}
Set-Content -Path $manifest -Value $xml -Encoding UTF8
Write-Host "manifest patched, banner copied"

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
    tauri android build --apk --target $t
    if ($LASTEXITCODE -ne 0) { Fail "tauri android build --target $t failed" }

    $abi     = if ($t -eq "aarch64") { "arm64" } else { "armv7" }
    $unsigned = Join-Path $apkDir "app-universal-release-unsigned.apk"
    $final    = Join-Path $outDir "CineStream-$version-$abi.apk"

    if ($NoSign) {
        Copy-Item -Force $unsigned $final
    } else {
        # keystore (created on first run)
        $keystoreDir = Join-Path (Split-Path -Parent $srcTauri) "keystore"
        $ks          = Join-Path $keystoreDir "cinestream-release.keystore"
        New-Item -ItemType Directory -Force -Path $keystoreDir | Out-Null
        if (-not (Test-Path $ks)) {
            Write-Host "== Creating signing keystore =="
            & (Join-Path $env:JAVA_HOME "bin\keytool.exe") -genkeypair -v `
                -keystore $ks -alias cinestream -keyalg RSA -keysize 2048 -validity 10000 `
                -storepass cinestream123 -keypass cinestream123 `
                -dname "CN=CineStream, OU=CineStream, O=CineStream, C=US"
        }
        $buildTools = Join-Path $env:ANDROID_HOME "build-tools"
        $bt = (Get-ChildItem $buildTools | Sort-Object Name -Descending | Select-Object -First 1).FullName
        $aligned = Join-Path $env:TEMP "cinestream-$abi-aligned.apk"
        & (Join-Path $bt "zipalign.exe") -f -p 4 $unsigned $aligned
        & (Join-Path $bt "apksigner.bat") sign --ks $ks --ks-pass pass:cinestream123 --out $final $aligned
        & (Join-Path $bt "apksigner.bat") verify $final
        if ($LASTEXITCODE -ne 0) { Fail "signing failed for $final" }
    }
    Write-Host "OK -> $final" -ForegroundColor Green
}

Write-Host ""
Write-Host "Done. Install on your TCL: Settings -> Device Preferences -> Security &"
Write-Host "Restrictions -> allow Unknown sources, then open the APK from a file manager."
Write-Host "See docs/ANDROID_TV_GUIDE.md for details."
