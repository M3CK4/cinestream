package com.cinestream.app

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import android.util.Log
import android.widget.Toast

class UpdateInstallReceiver : BroadcastReceiver() {
  companion object {
    private const val TAG = "CineStreamUpdater"
  }

  override fun onReceive(context: Context, intent: Intent) {
    val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
    val message = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: ""
    Log.i(TAG, "Install status=$status message=$message")

    when (status) {
      PackageInstaller.STATUS_PENDING_USER_ACTION -> {
        val confirmIntent: Intent? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
          intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
        } else {
          @Suppress("DEPRECATION")
          intent.getParcelableExtra(Intent.EXTRA_INTENT)
        }
        if (confirmIntent != null) {
          confirmIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
          try {
            context.startActivity(confirmIntent)
          } catch (e: Throwable) {
            Log.e(TAG, "Could not launch install confirmation dialog", e)
            Toast.makeText(
              context,
              "Could not open installer dialog: ${e.message ?: "unknown error"}",
              Toast.LENGTH_LONG
            ).show()
          }
        }
      }
      PackageInstaller.STATUS_SUCCESS -> {
        Toast.makeText(context, "CineStream updated successfully.", Toast.LENGTH_SHORT).show()
      }
      PackageInstaller.STATUS_FAILURE_CONFLICT -> {
        Toast.makeText(
          context,
          "Update blocked: signature conflict with installed app. Uninstall the old app once and install the release APK.",
          Toast.LENGTH_LONG
        ).show()
      }
      PackageInstaller.STATUS_FAILURE_INCOMPATIBLE -> {
        Toast.makeText(
          context,
          "Update incompatible with this TV (wrong ABI or lower version code).",
          Toast.LENGTH_LONG
        ).show()
      }
      PackageInstaller.STATUS_FAILURE_STORAGE -> {
        Toast.makeText(
          context,
          "Not enough free storage on this TV to install the update.",
          Toast.LENGTH_LONG
        ).show()
      }
      PackageInstaller.STATUS_FAILURE_INVALID -> {
        Toast.makeText(
          context,
          "Update APK is invalid or corrupted.",
          Toast.LENGTH_LONG
        ).show()
      }
      PackageInstaller.STATUS_FAILURE_ABORTED -> {
        Toast.makeText(context, "Update cancelled.", Toast.LENGTH_SHORT).show()
      }
      else -> {
        val detail = if (message.isNotBlank()) ": $message" else ""
        Toast.makeText(context, "Update failed$detail", Toast.LENGTH_LONG).show()
      }
    }
  }
}
