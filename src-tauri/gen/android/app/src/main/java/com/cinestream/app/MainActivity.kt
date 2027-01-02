package com.cinestream.app

import android.content.Context
import android.os.Bundle
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  companion object {
    init {
      System.loadLibrary("cinestream_app_lib")
    }

    @JvmStatic
    external fun initializeRustlsPlatformVerifier(context: Context)
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    initializeRustlsPlatformVerifier(applicationContext)
    AppUpdater.attach(this)
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    AdBlock.install(webView)
    AdBlock.installForServiceWorkers()
  }
}
