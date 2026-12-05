package io.github.elfunkhauser.yeetletics

import android.Manifest
import android.bluetooth.BluetoothManager
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Color
import android.location.LocationManager
import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.WindowManager
import android.webkit.WebView
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.core.location.LocationManagerCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.util.function.BooleanSupplier
import java.util.function.IntSupplier

class MainActivity : TauriActivity() {
  private external fun initializeNative(
    context: Context,
    bluetoothAllowed: BooleanSupplier,
    needsLocation: Boolean,
    bluetoothState: IntSupplier,
    locationEnabled: BooleanSupplier
  )

  private var insetReceiver: JavaScriptReplyProxy? = null

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    if (!WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return
    val origins = mutableSetOf("http://tauri.localhost")
    if (BuildConfig.DEBUG) origins.add("http://127.0.0.1:1420")
    WebViewCompat.addWebMessageListener(webView, "spinbertSystemBars", origins) { _, message, _, mainFrame, receiver ->
      if (mainFrame) {
        val light = message.data == "light"
        val controller = WindowCompat.getInsetsController(window, window.decorView)
        controller.isAppearanceLightStatusBars = light
        controller.isAppearanceLightNavigationBars = light
        insetReceiver = receiver
        ViewCompat.requestApplyInsets(findViewById(android.R.id.content))
      }
    }
    if (Build.VERSION.SDK_INT >= 37) {
      val permission = Manifest.permission.ACCESS_LOCAL_NETWORK
      WebViewCompat.addWebMessageListener(webView, "spinbertLocalNetwork", origins) { _, message, _, mainFrame, receiver ->
        if (mainFrame && message.data == "request") {
          fun reply() {
            val granted = checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
            receiver.postMessage(if (granted) "granted" else "denied")
          }
          if (checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED) reply()
          else requestPermissions(arrayOf(permission)) { reply() }
        }
      }
    }
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    val needsLocation = Build.VERSION.SDK_INT < Build.VERSION_CODES.S
    val permissions = if (needsLocation) {
      arrayOf(Manifest.permission.ACCESS_FINE_LOCATION)
    } else {
      arrayOf(Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT)
    }
    val context = applicationContext
    val bluetoothAllowed = BooleanSupplier {
      permissions.all { context.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }
    }
    val bluetoothState = IntSupplier {
      val adapter = context.getSystemService(BluetoothManager::class.java)?.adapter
      when {
        adapter == null -> -1
        adapter.isEnabled -> 1
        else -> 0
      }
    }
    val locationEnabled = BooleanSupplier {
      !needsLocation || context.getSystemService(LocationManager::class.java)
        ?.let(LocationManagerCompat::isLocationEnabled) == true
    }
    System.loadLibrary("training_desktop")
    initializeNative(context, bluetoothAllowed, needsLocation, bluetoothState, locationEnabled)
    window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
    val systemBar = SystemBarStyle.dark(Color.TRANSPARENT)
    enableEdgeToEdge(statusBarStyle = systemBar, navigationBarStyle = systemBar)
    super.onCreate(savedInstanceState)
    val content = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val edges = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
      val keyboard = insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
      val receiver = insetReceiver
      if (receiver == null) {
        view.setPadding(edges.left, edges.top, edges.right, maxOf(edges.bottom, keyboard))
      } else {
        view.setPadding(0, 0, 0, keyboard)
        // Older Android WebViews do not expose system bars through CSS safe-area-inset.
        val bottom = (edges.bottom - keyboard).coerceAtLeast(0)
        receiver.postMessage(listOf(edges.top, edges.right, bottom, edges.left).joinToString(" ") {
          "${it / resources.displayMetrics.density}px"
        })
      }
      WindowInsetsCompat.CONSUMED
    }

    val requested = permissions.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
    if (requested.isNotEmpty()) requestPermissions(requested.toTypedArray(), 1)
  }
}
