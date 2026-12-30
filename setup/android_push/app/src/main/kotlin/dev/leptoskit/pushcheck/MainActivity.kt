package dev.leptoskit.pushcheck

import android.app.Activity
import android.app.NotificationManager
import android.content.Intent
import android.os.Bundle
import android.util.Log
import android.widget.TextView
import dev.leptoskit.bridge.PluginException
import dev.leptoskit.plugins.notifications.NotificationsPlugin
import dev.leptoskit.plugins.notifications.ReceivedNotifications
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * An app with LeptosKit's notifications plugin and nothing else. It calls
 * the plugin with the bytes an app's Rust sends, and logs what comes back.
 * The plugin does the rest itself: this app has no code for a push.
 */
class MainActivity : Activity() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private lateinit var plugin: NotificationsPlugin
    private lateinit var screen: TextView

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        plugin = NotificationsPlugin(this)
        screen = TextView(this).apply { text = "Home" }
        setContentView(screen)
        opened()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        opened()
    }

    override fun onDestroy() {
        scope.cancel()
        plugin.close()
        super.onDestroy()
    }

    private fun opened() {
        // Android folds a pile of notifications into one, and a tap would
        // only unfold it.
        getSystemService(NotificationManager::class.java).cancelAll()
        val key = intent.getStringExtra("vapid")
        val replace = intent.getBooleanExtra("replace", false)

        scope.launch {
            showWhatWasTapped()
            key?.let { register(it, replace) }
        }
    }

    private suspend fun register(
        key: String,
        replace: Boolean,
    ) {
        val line = JSONObject().put("event", "registered")

        try {
            val reply = plugin.invoke(NotificationsPlugin.REMOTE_REGISTER, request { text(key).putInt(if (replace) 1 else 0) }).reader()
            reply.getLong()
            line.put("state", reply.getInt())

            // The driver takes these out of every log it keeps.
            for (field in listOf("said", "p256dh", "auth")) if (reply.hasRemaining()) line.put(field, reply.text())
        } catch (error: PluginException) {
            line.put("said", "plugin error ${error.code}")
        }

        log(line)
    }

    /** Goes where the tapped notification says, as an app does. */
    private suspend fun showWhatWasTapped() {
        val reply = plugin.invoke(NotificationsPlugin.RECEIVED, request { putInt(0) }).reader()

        repeat(reply.getInt()) {
            val kind = reply.getInt()
            val (_, _, payload) = List(3) { reply.text() }

            if (kind == ReceivedNotifications.OPENED) {
                val route = JSONObject(payload).optString("lklink")
                screen.text = "Opened from a push\n$route"
                log(JSONObject().put("event", "opened").put("route", route))
            }
        }
    }

    /** The bridge's form: little-endian, each text after its length. */
    private fun request(write: ByteBuffer.() -> Unit): ByteBuffer =
        ByteBuffer
            .allocate(REQUEST_BYTES)
            .order(ByteOrder.LITTLE_ENDIAN)
            .apply(write)
            .apply { flip() }

    private fun ByteArray.reader() = ByteBuffer.wrap(this).order(ByteOrder.LITTLE_ENDIAN)

    private fun ByteBuffer.text(value: String): ByteBuffer = putInt(value.length).put(value.toByteArray())

    private fun ByteBuffer.text(): String = ByteArray(getInt()).also(::get).toString(Charsets.UTF_8)

    /** The time keeps two alike lines apart. */
    private fun log(line: JSONObject) {
        Log.i("PUSHCHECK", line.put("at", System.nanoTime()).toString())
    }

    private companion object {
        const val REQUEST_BYTES = 128
    }
}
