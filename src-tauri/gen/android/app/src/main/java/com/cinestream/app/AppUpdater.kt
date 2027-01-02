package com.cinestream.app

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import java.io.File
import java.lang.ref.WeakReference

object AppUpdater {
  @Volatile
  private var currentActivity: WeakReference<Activity>? = null

  @JvmStatic
  external fun initNative()

  fun attach(activity: Activity) {
    currentActivity = WeakReference(activity)
    initNative()
  }

  /**
   * Called from Rust (src/lib.rs) after downloading the APK into cacheDir.
   * Returns:
   *   "started"           - Android package installer launched
   *   "permission_needed" - opened system settings to allow unknown app installs
   *   "error:<message>"   - could not launch the installer
   */
  @JvmStatic
  fun installApk(path: String): String {
    val activity = currentActivity?.get() ?: return "error:App window is unavailable."
    val apkFile = File(path)
    if (!apkFile.exists() || apkFile.length() == 0L) {
      return "error:Downloaded update file is missing."
    }

    // Android 8+ requires per-app permission to install APKs.
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !activity.packageManager.canRequestPackageInstalls()) {
      return try {
        val settingsIntent = Intent(
          Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
          Uri.parse("package:${activity.packageName}")
        ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        activity.runOnUiThread {
          activity.startActivity(settingsIntent)
        }
        "permission_needed"
      } catch (e: Exception) {
        "error:Please allow installing unknown apps for CineStream in Settings."
      }
    }

    return try {
      val uri = FileProvider.getUriForFile(
        activity,
        "${activity.packageName}.fileprovider",
        apkFile
      )
      val intent = Intent(Intent.ACTION_VIEW).apply {
        setDataAndType(uri, "application/vnd.android.package-archive")
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
      }
      activity.runOnUiThread {
        activity.startActivity(intent)
      }
      "started"
    } catch (e: Exception) {
      "error:${e.message ?: "Could not launch the Android installer."}"
    }
  }
}
