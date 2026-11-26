package com.cinestream.app

import android.os.Bundle
import android.net.Uri
import android.view.View
import android.view.ViewGroup
import android.webkit.*
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

class MainActivity : TauriActivity() {
  private var fullscreenView: View? = null
  private var fullscreenCallback: WebChromeClient.CustomViewCallback? = null
  private lateinit var fullscreenBackCallback: OnBackPressedCallback

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    fullscreenBackCallback = object : OnBackPressedCallback(false) {
      override fun handleOnBackPressed() {
        hideFullscreenView(notifyWebView = true)
      }
    }
    onBackPressedDispatcher.addCallback(this, fullscreenBackCallback)
  }

  override fun onWebViewCreate(webView: WebView) {
    val rustWebView = webView as RustWebView
    AdBlock.installForServiceWorkers()
    // Tauri sets its own clients right after this callback returns, which would
    // overwrite ours. post() runs this once that setup has finished.
    webView.post {
      webView.settings.javaScriptCanOpenWindowsAutomatically = false
      // Without this, pop-ups load on top of the app instead of being refused.
      webView.settings.setSupportMultipleWindows(true)
      webView.webChromeClient = FullscreenWebChromeClient(this, rustWebView.id)
      AdBlock.install(webView)
    }
  }

  fun showFullscreenView(view: View, callback: WebChromeClient.CustomViewCallback) {
    if (fullscreenView != null) {
      callback.onCustomViewHidden()
      return
    }

    fullscreenView = view
    fullscreenCallback = callback
    fullscreenBackCallback.isEnabled = true
    WindowInsetsControllerCompat(window, window.decorView).apply {
      systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
      hide(WindowInsetsCompat.Type.systemBars())
    }
    addContentView(
      view,
      ViewGroup.LayoutParams(
        ViewGroup.LayoutParams.MATCH_PARENT,
        ViewGroup.LayoutParams.MATCH_PARENT
      )
    )
  }

  fun hideFullscreenView(notifyWebView: Boolean = false) {
    val view = fullscreenView ?: return
    val callback = fullscreenCallback
    fullscreenView = null
    fullscreenCallback = null
    fullscreenBackCallback.isEnabled = false

    (view.parent as? ViewGroup)?.removeView(view)
    WindowInsetsControllerCompat(window, window.decorView).show(WindowInsetsCompat.Type.systemBars())
    if (notifyWebView) callback?.onCustomViewHidden()
  }
}

private class FullscreenWebChromeClient(
  private val activity: MainActivity,
  webViewId: String
) : WebChromeClient() {
  private val tauriClient = RustWebChromeClient(activity, webViewId)

  override fun onShowCustomView(view: View, callback: CustomViewCallback) {
    activity.showFullscreenView(view, callback)
  }

  override fun onHideCustomView() {
    activity.hideFullscreenView()
  }

  // Refuse every new window.
  override fun onCreateWindow(
    view: WebView,
    isDialog: Boolean,
    isUserGesture: Boolean,
    resultMsg: android.os.Message
  ): Boolean = false

  override fun onPermissionRequest(request: PermissionRequest) {
    tauriClient.onPermissionRequest(request)
  }

  override fun getDefaultVideoPoster(): android.graphics.Bitmap {
    return tauriClient.defaultVideoPoster
  }

  override fun onJsAlert(view: WebView, url: String, message: String, result: JsResult): Boolean {
    if (!AdBlock.isAppPage(Uri.parse(url))) {
      result.cancel()
      return true
    }
    return tauriClient.onJsAlert(view, url, message, result)
  }

  override fun onJsConfirm(view: WebView, url: String, message: String, result: JsResult): Boolean {
    if (!AdBlock.isAppPage(Uri.parse(url))) {
      result.cancel()
      return true
    }
    return tauriClient.onJsConfirm(view, url, message, result)
  }

  override fun onJsPrompt(
    view: WebView,
    url: String,
    message: String,
    defaultValue: String,
    result: JsPromptResult
  ): Boolean {
    return tauriClient.onJsPrompt(view, url, message, defaultValue, result)
  }

  override fun onGeolocationPermissionsShowPrompt(
    origin: String,
    callback: GeolocationPermissions.Callback
  ) {
    tauriClient.onGeolocationPermissionsShowPrompt(origin, callback)
  }

  override fun onShowFileChooser(
    webView: WebView,
    filePathCallback: ValueCallback<Array<Uri?>?>,
    fileChooserParams: FileChooserParams
  ): Boolean {
    return tauriClient.onShowFileChooser(webView, filePathCallback, fileChooserParams)
  }

  override fun onConsoleMessage(consoleMessage: ConsoleMessage): Boolean {
    return tauriClient.onConsoleMessage(consoleMessage)
  }

  override fun onReceivedTitle(view: WebView, title: String) {
    tauriClient.onReceivedTitle(view, title)
  }
}

