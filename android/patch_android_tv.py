#!/usr/bin/env python3
"""
Patch the Tauri-generated Android project for Android TV (and phones):

 1. Copy the TV banner (320x180) into res/drawable-xhdpi/banner.png
 2. <application android:banner="@drawable/banner">  (TV home-screen tile)
 3. <uses-feature touchscreen required=false>        (remote-only devices)
 4. Remove android:screenOrientation from MainActivity (phones must rotate —
    the UI has a vertical phone layout; Android TV is physically landscape
    anyway, and a forced landscape made phone builds render the desktop UI).

Idempotent: safe to run multiple times. Run AFTER `cargo tauri android init`.

Usage: python3 patch_android_tv.py [path-to-gen-android]
"""
import re
import shutil
import sys
from pathlib import Path

# <project> = the folder containing src-tauri/ and android/
PROJECT_ROOT = Path(__file__).resolve().parent.parent
BANNER_SRC = PROJECT_ROOT / "src-tauri" / "gen-assets" / "banner.png"


def patch(manifest: Path) -> bool:
    xml = manifest.read_text(encoding="utf-8")
    original = xml

    # 1. touchscreen not required (TV remotes)
    if "android.hardware.touchscreen" not in xml:
        xml = xml.replace(
            '<uses-feature android:name="android.software.leanback"',
            '<uses-feature android:name="android.hardware.touchscreen" android:required="false" />\n'
            '    <uses-feature android:name="android.software.leanback"',
            1,
        )

    # 2. TV banner on <application>
    if "android:banner" not in xml:
        xml = xml.replace(
            "<application\n",
            '<application\n        android:banner="@drawable/banner"\n',
            1,
        )

    # 4. no forced orientation: phones rotate, TVs are always landscape
    if "android:screenOrientation" in xml:
        xml = re.sub(r"\n\s*android:screenOrientation=\"[^\"]*\"", "", xml)

    if xml != original:
        manifest.write_text(xml, encoding="utf-8")
        return True
    return False


def main() -> None:
    gen_dir = Path(sys.argv[1]) if len(sys.argv) > 1 else \
        PROJECT_ROOT / "src-tauri" / "gen" / "android"
    res = gen_dir / "app" / "src" / "main" / "res"
    manifest = gen_dir / "app" / "src" / "main" / "AndroidManifest.xml"

    if not manifest.exists():
        sys.exit(f"ERROR: {manifest} not found - run 'cargo tauri android init' first")

    banner_dst = res / "drawable-xhdpi" / "banner.png"
    banner_dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(BANNER_SRC, banner_dst)
    print(f"banner copied -> {banner_dst}")

    if patch(manifest):
        print(f"manifest patched -> {manifest}")
    else:
        print("manifest already patched (no changes)")
    print("done")


if __name__ == "__main__":
    main()
