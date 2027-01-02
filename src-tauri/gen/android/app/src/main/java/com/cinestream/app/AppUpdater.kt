package com.cinestream.app

import android.app.Activity
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Log
import androidx.core.content.FileProvider
import java.io.File
import java.io.FileInputStream
import java.lang.ref.WeakReference
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

object AppUpdater {
  private const val TAG = "CineStreamUpdater"
  const val ACTION_INSTALL_STATUS = "com.cinestream.app.INSTALL_STATUS"

  @Volatile
  private var currentActivity: WeakReference<Activity>? = null

  @JvmStatic
  external fun initNative()

  fun attach(activity: Activity) {
    currentActivity = WeakReference(activity)
    initNative()
  }

  private fun isValidApkFile(apkFile: File): Boolean {
    if (!apkFile.exists() || apkFile.length() < 100_000L) return false
    return try {
      FileInputStream(apkFile).use { input ->
        val header = ByteArray(4)
        val read = input.read(header)
        read == 4 &&
          header[0] == 0x50.toByte() && // 'P'
          header[1] == 0x4B.toByte() && // 'K'
          header[2] == 0x03.toByte() &&
          header[3] == 0x04.toByte()
      }
    } catch (e: Exception) {
      false
    }
  }

  private fun runOnUiSync(activity: Activity, block: () -> String): String {
    var result = "error:UI operation timed out."
    val latch = CountDownLatch(1)
    activity.runOnUiThread {
      result = try {
        block()
      } catch (e: Throwable) {
        Log.e(TAG, "UI action failed", e)
        "error:${e.message ?: e.javaClass.simpleName}"
      } finally {
        latch.countDown()
      }
    }
    latch.await(10, TimeUnit.SECONDS)
    return result
  }

  /**
   * Called from Rust (src/lib.rs) after downloading the APK into cacheDir.
   * Uses Android's PackageInstaller session API so Android TV properly shows
   * the install prompt and reports exact failure reasons instead of closing silently.
   */
  @JvmStatic
  fun installApk(path: String): String {
    val activity = currentActivity?.get() ?: return "error:App window is unavailable."
    val apkFile = File(path)
    if (!isValidApkFile(apkFile)) {
      return "error:Downloaded update file is invalid or incomplete."
    }

    // Android 8+ requires per-app permission to install APKs.
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !activity.packageManager.canRequestPackageInstalls()) {
      return runOnUiSync(activity) {
        val settingsIntent = Intent(
          Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
          Uri.parse("package:${activity.packageName}")
        ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        activity.startActivity(settingsIntent)
        "permission_needed"
      }
    }

    // Primary path: PackageInstaller session API (reliable on Android TV 8–14).
    try {
      val packageInstaller = activity.packageManager.packageInstaller
      val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
        setAppPackageName(activity.packageName)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
          setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        }
      }
      val sessionId = packageInstaller.createSession(params)
      packageInstaller.openSession(sessionId).use { session ->
        session.openWrite("cinestream-update.apk", 0, apkFile.length()).use { out ->
          FileInputStream(apkFile).use { input ->
            input.copyTo(out)
          }
          session.fsync(out)
        }

        val statusIntent = Intent(activity, UpdateInstallReceiver::class.java).apply {
          action = ACTION_INSTALL_STATUS
        }
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or
          if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
        val pendingIntent = PendingIntent.getBroadcast(activity, sessionId, statusIntent, flags)
        session.commit(pendingIntent.intentSender)
      }
      Log.i(TAG, "PackageInstaller session committed successfully (${apkFile.length()} bytes)")
      return "started"
    } catch (e: Throwable) {
      Log.w(TAG, "PackageInstaller session failed, falling back to ACTION_VIEW: ${e.message}")
    }

    // Fallback path: classic ACTION_VIEW intent with synchronous error catching.
    return runOnUiSync(activity) {
      val uri = FileProvider.getUriForFile(
        activity,
        "${activity.packageName}.fileprovider",
        apkFile
      )
      val intent = Intent(Intent.ACTION_VIEW).apply {
        setDataAndType(uri, "application/vnd.android.package-archive")
        addFlags(
          Intent.FLAG_GRANT_READ_URI_PERMISSION or
            Intent.FLAG_ACTIVITY_NEW_TASK or
            Intent.FLAG_ACTIVITY_CLEAR_TOP
        )
        putExtra(Intent.EXTRA_NOT_UNKNOWN_SOURCE, true)
      }
      if (intent.resolveActivity(activity.packageManager) == null) {
        return@runOnUiSync "error:No package installer found on this TV."
      }
      activity.startActivity(intent)
      "started"
    }
  }
}
