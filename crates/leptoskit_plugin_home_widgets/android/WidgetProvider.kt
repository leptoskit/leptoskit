package dev.leptoskit.plugins.homewidgets

import android.app.AlarmManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.util.Base64
import dev.leptoskit.bridge.PluginException
import kotlinx.coroutines.CompletableDeferred
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Draws one `[[native.widgets]]` entry. The build generates a subclass for each
 * and declares it in the manifest, unexported, so only the system and the
 * app's own widgets can reach it.
 */
abstract class LeptosKitWidgetProvider(
    private val kind: String,
) : AppWidgetProvider() {
    override fun onReceive(
        context: Context,
        intent: Intent,
    ) {
        when (intent.action) {
            ACTION_PRESS -> {
                val button = intent.data?.schemeSpecificPart ?: return
                WidgetPresses.record(context, WidgetPress(kind, button, System.currentTimeMillis()))
            }

            ACTION_DRAW -> {
                draw(context, ComponentName(context, javaClass), kind)
            }

            else -> {
                super.onReceive(context, intent)
            }
        }
    }

    override fun onUpdate(
        context: Context,
        manager: AppWidgetManager,
        ids: IntArray,
    ) = draw(context, ComponentName(context, javaClass), kind)

    override fun onAppWidgetOptionsChanged(
        context: Context,
        manager: AppWidgetManager,
        id: Int,
        options: Bundle,
    ) = draw(context, ComponentName(context, javaClass), kind)

    override fun onDisabled(context: Context) {
        context
            .getSystemService(AlarmManager::class.java)
            ?.cancel(nextDraw(context, ComponentName(context, javaClass)))
    }

    companion object {
        internal const val ACTION_PRESS = "dev.leptoskit.widget.PRESS"
        private const val ACTION_DRAW = "dev.leptoskit.widget.DRAW"

        /** The receiver metadata that names the widget a generated provider draws. */
        internal const val KIND = "dev.leptoskit.widget.kind"

        /** Draws every placed copy of [kind], and again when it next changes by itself. */
        internal fun draw(
            context: Context,
            provider: ComponentName,
            kind: String,
        ) {
            val manager = AppWidgetManager.getInstance(context) ?: return
            val ids = manager.getAppWidgetIds(provider)

            if (ids.isEmpty()) return
            val content = WidgetPublications.read(context, kind)

            if (content == null) {
                manager.updateAppWidget(ids, WidgetViews.empty(context, kind))

                return
            }

            val now = System.currentTimeMillis()
            val views = WidgetViews(context, provider, content)
            val picture = content.pictureAt(now)

            for (id in ids) {
                manager.updateAppWidget(id, views.picture(picture, manager.getAppWidgetOptions(id)))
            }

            val alarms = context.getSystemService(AlarmManager::class.java) ?: return
            val change = content.changeAfter(now)

            if (change == null) {
                alarms.cancel(nextDraw(context, provider))
            } else {
                // Inexact, and not worth waking the phone for: nobody is
                // looking at a widget while the screen is off.
                alarms.set(AlarmManager.RTC, change, nextDraw(context, provider))
            }
        }

        private fun nextDraw(
            context: Context,
            provider: ComponentName,
        ): PendingIntent =
            PendingIntent.getBroadcast(
                context,
                0,
                Intent(ACTION_DRAW).setComponent(provider),
                PendingIntent.FLAG_IMMUTABLE,
            )
    }
}

/** What the app last published for each widget. */
internal object WidgetPublications {
    private const val PREFIX = HomeWidgetsPlugin.PREFIX + "widget."

    /** Stores [raw] and says whether that changed what [kind] shows. */
    fun write(
        context: Context,
        kind: String,
        raw: ByteArray,
    ): Boolean {
        val encoded = Base64.encodeToString(raw, Base64.NO_WRAP)
        val prefs = preferences(context)

        if (prefs.getString(PREFIX + kind, null) == encoded) return false
        saved(prefs.edit().putString(PREFIX + kind, encoded).commit())

        return true
    }

    fun read(
        context: Context,
        kind: String,
    ): WidgetContent? {
        val encoded = preferences(context).getString(PREFIX + kind, null) ?: return null
        return try {
            WidgetContent.decode(ByteBuffer.wrap(Base64.decode(encoded, Base64.NO_WRAP)))
        } catch (_: PluginException) {
            // An update can leave bytes an older version wrote.
            null
        }
    }

    fun remove(
        context: Context,
        kind: String,
    ) = saved(preferences(context).edit().remove(PREFIX + kind).commit())
}

/** A button someone pressed, and when, in milliseconds since 1970. */
internal class WidgetPress(
    val kind: String,
    val button: String,
    val at: Long,
) {
    /** `layout::Press`: the widget, the button, and how many seconds ago. */
    fun encode(now: Long): ByteArray {
        val texts = listOf(kind, button).map { it.toByteArray(Charsets.UTF_8) }
        val buffer = ByteBuffer.allocate(12 + texts.sumOf { it.size }).order(ByteOrder.LITTLE_ENDIAN)

        for (text in texts) buffer.putInt(text.size).put(text)
        buffer.putInt(((now - at) / 1000).coerceIn(0, Int.MAX_VALUE.toLong()).toInt())

        return buffer.array()
    }
}

/**
 * Presses the app hasn't taken yet. They outlive the process, because a press
 * on a widget starts one without starting the app's interface. Receivers and
 * plugins both run on the main thread, so nothing here locks.
 */
internal object WidgetPresses {
    private const val KEY = HomeWidgetsPlugin.PREFIX + "presses"
    private const val MAXIMUM = 32
    private var waiting: CompletableDeferred<Unit>? = null

    fun record(
        context: Context,
        press: WidgetPress,
    ) {
        val entry = JSONObject().put("kind", press.kind).put("button", press.button).put("at", press.at)
        store(context, (stored(context) + entry).takeLast(MAXIMUM))
        waiting?.complete(Unit)
    }

    /** Waits for the next press, oldest first. A newer call ends an older one. */
    suspend fun next(context: Context): WidgetPress {
        waiting?.completeExceptionally(PluginException(PluginException.CANCELLED))

        while (true) {
            take(context)?.let { return it }
            val signal = CompletableDeferred<Unit>()
            waiting = signal

            try {
                signal.await()
            } finally {
                if (waiting === signal) waiting = null
            }
        }
    }

    private fun take(context: Context): WidgetPress? {
        val entries = stored(context)

        val oldest = entries.firstOrNull() ?: return null
        // Saved before it is acted on, so a press never runs twice.
        store(context, entries.drop(1))
        return WidgetPress(
            oldest.optString("kind"),
            oldest.optString("button"),
            oldest.optLong("at"),
        )
    }

    private fun stored(context: Context): List<JSONObject> =
        try {
            val entries = JSONArray(preferences(context).getString(KEY, null) ?: "[]")
            List(entries.length(), entries::getJSONObject)
        } catch (_: JSONException) {
            emptyList()
        }

    private fun store(
        context: Context,
        entries: List<JSONObject>,
    ) = saved(preferences(context).edit().putString(KEY, JSONArray(entries).toString()).commit())
}

private fun preferences(context: Context) = context.applicationContext.getSharedPreferences(HomeWidgetsPlugin.PREFS, Context.MODE_PRIVATE)

private fun saved(committed: Boolean) {
    if (!committed) throw PluginException(PluginException.NATIVE)
}
