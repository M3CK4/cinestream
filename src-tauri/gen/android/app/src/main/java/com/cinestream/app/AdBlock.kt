package com.cinestream.app

import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.webkit.*
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.ByteArrayInputStream

object AdBlock {
  // Implemented in Rust (src/adblock.rs).
  @JvmStatic
  external fun shouldBlock(url: String, sourceUrl: String, requestType: String, method: String): Boolean

  fun isAppPage(url: Uri): Boolean {
    if (url.toString() == "about:blank") return true
    // `tauri android dev` can serve the UI from a local network address.
    if (BuildConfig.DEBUG && (url.scheme == "http")) return true
    return (url.scheme == "http" || url.scheme == "https") && url.host == "tauri.localhost"
  }

  fun install(webView: WebView) {
    val inner: WebViewClient? = when {
      Build.VERSION.SDK_INT >= Build.VERSION_CODES.O -> webView.webViewClient
      WebViewFeature.isFeatureSupported(WebViewFeature.GET_WEB_VIEW_CLIENT) ->
        WebViewCompat.getWebViewClient(webView)
      else -> null
    }
    if (inner == null) {
      android.util.Log.w("CineStream", "This Android WebView is too old for ad blocking")
      return
    }
    webView.webViewClient = AdBlockWebViewClient(inner)
  }

  fun installForServiceWorkers() {
    try {
      ServiceWorkerController.getInstance().setServiceWorkerClient(object : ServiceWorkerClient() {
        override fun shouldInterceptRequest(request: WebResourceRequest): WebResourceResponse? =
          blockedResponse(request)
      })
    } catch (e: Throwable) {
      android.util.Log.w("CineStream", "ServiceWorker ad blocking unavailable: ${e.message}")
    }
  }

  /** An empty response if the request is an ad, otherwise null (load normally). */
  fun blockedResponse(request: WebResourceRequest): WebResourceResponse? {
    if (request.isForMainFrame) return null
    val url = request.url
    if (url.scheme != "http" && url.scheme != "https") return null
    if (url.host == "tauri.localhost" || url.host == "ipc.localhost") return null

    val path = request.url.path?.lowercase() ?: ""
    if (path == "/af.js" || path.endsWith("/af.js") || path.endsWith("/popunder.js") || path.endsWith("/popup.js")) {
      return WebResourceResponse(
        "text/plain", "utf-8", 204, "No Content",
        emptyMap<String, String>(), ByteArrayInputStream(ByteArray(0))
      )
    }

    val source = header(request, "Referer") ?: "http://tauri.localhost/"
    if (!shouldBlock(url.toString(), source, requestType(request), request.method)) return null

    return WebResourceResponse(
      "text/plain", "utf-8", 204, "No Content",
      emptyMap<String, String>(), ByteArrayInputStream(ByteArray(0))
    )
  }

  private fun header(request: WebResourceRequest, name: String): String? =
    request.requestHeaders.entries.firstOrNull { it.key.equals(name, ignoreCase = true) }?.value

  // Android does not report the resource type, so estimate it.
  private fun requestType(request: WebResourceRequest): String {
    val accept = (header(request, "Accept") ?: "").lowercase()
    val path = request.url.path?.lowercase() ?: ""
    return when {
      accept.startsWith("text/html") || accept.contains("text/html") -> "subdocument"
      accept.startsWith("text/css") || path.endsWith(".css") -> "stylesheet"
      path.endsWith(".js") || path.endsWith(".mjs") -> "script"
      accept.startsWith("image/") -> "image"
      path.endsWith(".m3u8") || path.endsWith(".ts") || path.endsWith(".mp4") -> "media"
      else -> "xmlhttprequest"
    }
  }
}

/** Adds blocking on top of Tauri's WebViewClient and forwards everything else to it. */
private class AdBlockWebViewClient(private val inner: WebViewClient) : WebViewClient() {
  override fun shouldInterceptRequest(
    view: WebView,
    request: WebResourceRequest
  ): WebResourceResponse? =
    AdBlock.blockedResponse(request) ?: inner.shouldInterceptRequest(view, request)

  override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
    val url = request.url
    // Returning true cancels the navigation.
    if (request.isForMainFrame) {
      if (!AdBlock.isAppPage(url)) return true
    } else {
      // Blocks intent://, market:// and similar app-launching links from ads.
      val allowed = listOf("http", "https", "about", "blob", "data")
      if (url.scheme !in allowed || AdBlock.blockedResponse(asSubframe(request)) != null) return true
    }
    return inner.shouldOverrideUrlLoading(view, request)
  }

  private fun asSubframe(request: WebResourceRequest): WebResourceRequest =
    object : WebResourceRequest by request {
      override fun getRequestHeaders(): Map<String, String> =
        request.requestHeaders + ("Accept" to "text/html")
    }

  override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) =
    inner.onPageStarted(view, url, favicon)

  override fun onPageFinished(view: WebView, url: String) = inner.onPageFinished(view, url)

  override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) =
    inner.doUpdateVisitedHistory(view, url, isReload)

  override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) =
    inner.onReceivedError(view, request, error)
}
