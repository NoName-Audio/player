package dev.verncat.player

import android.content.ClipData
import android.content.Intent
import android.content.res.Configuration
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.OpenableColumns
import android.provider.Settings
import android.webkit.JavascriptInterface
import android.webkit.MimeTypeMap
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.FileProvider
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.updatePadding
import org.json.JSONArray
import java.io.File
import java.lang.ref.WeakReference
import kotlin.math.roundToInt

class MainActivity : TauriActivity() {

    private var webViewRef: WeakReference<WebView>? = null
    private var multicastLock: WifiManager.MulticastLock? = null

    private val pickFiles = registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        if (uris.isEmpty()) return@registerForActivityResult
        Thread {
            val dir = File(cacheDir, "picked/${System.currentTimeMillis()}").apply { mkdirs() }
            val paths = JSONArray()
            for (uri in uris) {
                try {
                    val name = contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                        if (it.moveToFirst()) it.getString(0) else null
                    } ?: uri.lastPathSegment ?: "file"
                    val safeName = name.replace(Regex("[\\\\/:*?\"<>|]"), "_")
                    var target = File(dir, safeName)
                    var duplicate = 0
                    while (target.exists()) {
                        duplicate++
                        target = File(File(dir, duplicate.toString()).apply { mkdirs() }, safeName)
                    }
                    contentResolver.openInputStream(uri)?.use { input ->
                        target.outputStream().use { input.copyTo(it) }
                    } ?: continue
                    paths.put(target.absolutePath)
                } catch (_: Exception) {}
            }
            webViewRef?.get()?.post {
                webViewRef?.get()?.evaluateJavascript("window._onAndroidFilesPicked && window._onAndroidFilesPicked($paths)", null)
            }
        }.start()
    }

    companion object {
        var instance: WeakReference<MainActivity>? = null
    }

    /** Called by MediaPlaybackService to forward notification button presses to JS. */
    fun sendToJs(action: String) {
        webViewRef?.get()?.post {
            webViewRef?.get()?.evaluateJavascript(
                "window._mediaControl && window._mediaControl('$action')", null
            )
        }
    }

    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        webViewRef = WeakReference(webView)
        applyFontScale(webView, resources.configuration)
        webView.addJavascriptInterface(object : Any() {

            @JavascriptInterface
            fun primaryStoragePath(): String? = try {
                Environment.getExternalStorageDirectory().canonicalPath
            } catch (_: java.io.IOException) {
                null
            }

            @JavascriptInterface
            fun openFolder(relativePath: String) {
                val encoded = Uri.encode(relativePath)
                val uri = Uri.parse(
                    "content://com.android.externalstorage.documents/document/primary%3A$encoded"
                )
                val intent = Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(uri, "vnd.android.document/directory")
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                try { startActivity(intent) } catch (_: Exception) {}
            }

            @JavascriptInterface
            fun shareFile(relativePath: String) {
                try {
                    val baseDir = Environment.getExternalStorageDirectory().resolve("Player").canonicalFile
                    val target = baseDir.resolve(relativePath).canonicalFile
                    if (!target.exists()) return
                    if (target.path != baseDir.path && !target.path.startsWith(baseDir.path + File.separator)) {
                        return
                    }

                    val uri = FileProvider.getUriForFile(
                        this@MainActivity,
                        "$packageName.fileprovider",
                        target
                    )
                    val mimeType = contentResolver.getType(uri)
                        ?: MimeTypeMap.getSingleton()
                            .getMimeTypeFromExtension(target.extension.lowercase())
                        ?: "audio/*"

                    val intent = Intent(Intent.ACTION_SEND).apply {
                        type = mimeType
                        putExtra(Intent.EXTRA_STREAM, uri)
                        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                        clipData = ClipData.newUri(contentResolver, target.name, uri)
                    }

                    startActivity(Intent.createChooser(intent, "Share track"))
                } catch (_: Exception) {}
            }

            /** Called from JS when track/play state changes — starts/updates foreground service. */
            @JavascriptInterface
            fun updatePlayback(title: String, artist: String, isPlaying: Boolean, positionSec: Long, durationSec: Long, local: Boolean) {
                val intent = Intent(this@MainActivity, MediaPlaybackService::class.java).apply {
                    action = MediaPlaybackService.ACTION_UPDATE
                    putExtra(MediaPlaybackService.EXTRA_TITLE, title)
                    putExtra(MediaPlaybackService.EXTRA_ARTIST, artist)
                    putExtra(MediaPlaybackService.EXTRA_IS_PLAYING, isPlaying)
                    putExtra(MediaPlaybackService.EXTRA_LOCAL, local)
                    putExtra(MediaPlaybackService.EXTRA_POSITION, positionSec * 1000L)
                    putExtra(MediaPlaybackService.EXTRA_DURATION, durationSec * 1000L)
                }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    startForegroundService(intent)
                } else {
                    startService(intent)
                }
            }

            @JavascriptInterface
            fun pickAudioFiles() {
                runOnUiThread {
                    pickFiles.launch(arrayOf("audio/*", "video/*", "application/ogg", "application/octet-stream"))
                }
            }

            @JavascriptInterface
            fun clearPickedFiles() {
                File(cacheDir, "picked").deleteRecursively()
            }

            /** Called from JS when playback stops entirely. */
            @JavascriptInterface
            fun stopPlayback() {
                stopService(Intent(this@MainActivity, MediaPlaybackService::class.java))
            }
        }, "AndroidBridge")
    }

    private fun applyFontScale(webView: WebView, configuration: Configuration) {
        // WebView CSS pixels do not inherit Android's sp scaling. Set an absolute
        // percentage rather than multiplying the existing zoom on each update.
        webView.settings.textZoom = (configuration.fontScale * 100).roundToInt()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        webViewRef?.get()?.let { applyFontScale(it, newConfig) }
    }

    private external fun restorePlaybackWindow()

    override fun onCreate(savedInstanceState: Bundle?) {
        instance = WeakReference(this)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            if (!Environment.isExternalStorageManager()) {
                val intent = Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION).apply {
                    data = Uri.parse("package:$packageName")
                }
                startActivity(intent)
            }
        }
        Environment.getExternalStorageDirectory().resolve("Player").mkdirs()
        enableEdgeToEdge()

        // Acquire Wi-Fi multicast lock so mDNS (mdns-sd) can receive multicast packets
        val wm = applicationContext.getSystemService(WIFI_SERVICE) as WifiManager
        multicastLock = wm.createMulticastLock("player_mdns").apply {
            setReferenceCounted(true)
            acquire()
        }

        super.onCreate(savedInstanceState)
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                val webView = webViewRef?.get()
                if (webView?.canGoBack() == true) {
                    // Walk exactly one entry, including transient overlays, on every WebView version.
                    webView.evaluateJavascript("history.back()", null)
                } else {
                    isEnabled = false
                    try { onBackPressedDispatcher.onBackPressed() } finally { isEnabled = true }
                }
            }
        })
        // Older WebViews don't expose Android navigation bars through CSS safe-area insets.
        // Keep the WebView viewport above the bar even when drawing edge-to-edge.
        ViewCompat.setOnApplyWindowInsetsListener(findViewById(android.R.id.content)) { content, insets ->
            val navigationBars = WindowInsetsCompat.Type.navigationBars()
            val bars = insets.getInsets(navigationBars)
            content.updatePadding(left = bars.left, right = bars.right, bottom = bars.bottom)
            WindowInsetsCompat.Builder(insets).setInsets(navigationBars, Insets.NONE).build()
        }
        restorePlaybackWindow()
        if (savedInstanceState == null && intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0) {
            ShareInbox.receive(applicationContext, intent)
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        ShareInbox.receive(applicationContext, intent)
    }

    private var shareDialog: android.app.AlertDialog? = null

    internal fun showShareDialog(dialog: android.app.AlertDialog) {
        shareDialog?.dismiss()
        shareDialog = dialog
        dialog.show()
    }

    override fun onDestroy() {
        shareDialog?.dismiss()
        shareDialog = null
        if (instance?.get() === this) instance = null
        val webView = webViewRef?.get()
        webViewRef = null
        super.onDestroy()
        if (!isChangingConfigurations && webView != null) {
            // Wry drops the native bindings but does not destroy the Android WebView.
            (webView.parent as? android.view.ViewGroup)?.removeView(webView)
            webView.destroy()
        }
        multicastLock?.release()
        multicastLock = null
    }
}
