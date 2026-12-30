package dev.leptoskit.plugins.accessibility

import android.app.UiModeManager
import android.content.ComponentCallbacks
import android.content.Context
import android.content.res.Configuration
import android.database.ContentObserver
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import dev.leptoskit.bridge.NativePlugin
import dev.leptoskit.bridge.PluginException
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.suspendCancellableCoroutine
import java.nio.ByteBuffer
import kotlin.coroutines.resume

/** `Configuration.fontWeightAdjustment` first appears at this API level. */
private const val BOLD_TEXT_API = 31

/** `UiModeManager.getContrast` first appears at this API level. */
private const val CONTRAST_API = 34

/** What the Bold text setting adds to every font's weight. */
private const val BOLD_TEXT_WEIGHT = 300

/** Method identifiers. */
private const val SNAPSHOT = 0
private const val WAIT_FOR_CHANGE = 1
private const val ANNOUNCE = 2

/** The person's accessibility settings, with one change waiter, and announcements for TalkBack. */
class AccessibilityPlugin(
    context: Context,
) : NativePlugin {
    private val context = context.applicationContext
    private val handler = Handler(Looper.getMainLooper())
    private val manager = this.context.getSystemService(AccessibilityManager::class.java)
    private val uiMode = this.context.getSystemService(UiModeManager::class.java)
    private var waiter: CancellableContinuation<ByteArray>? = null
    private var previous = byteArrayOf()
    private var observers = listOf<() -> Unit>()
    private var closed = false
    override val name = "accessibility"
    override val methods = intArrayOf(SNAPSHOT, WAIT_FOR_CHANGE, ANNOUNCE)

    override suspend fun invoke(
        method: Int,
        payload: ByteBuffer,
    ): ByteArray {
        check(Looper.myLooper() == Looper.getMainLooper())

        if (closed) throw PluginException(PluginException.CANCELLED)

        return when (method) {
            SNAPSHOT -> snapshot(payload)
            WAIT_FOR_CHANGE -> awaitChange(payload)
            ANNOUNCE -> announce(decodeAnnouncement(payload))
            else -> throw PluginException(PluginException.UNAVAILABLE)
        }
    }

    override fun close() {
        check(Looper.myLooper() == Looper.getMainLooper())
        closed = true
        val pending = waiter
        cleanup()
        pending?.cancel()
    }

    /** Answers the current settings; the call takes no arguments. */
    private fun snapshot(payload: ByteBuffer): ByteArray {
        if (payload.hasRemaining()) throw PluginException(PluginException.INVALID_ARGUMENT)

        return settings().encode()
    }

    /** Suspends until a setting differs from the caller's last ones. */
    private suspend fun awaitChange(payload: ByteBuffer): ByteArray {
        val expected = validateSettings(payload)

        if (waiter?.isActive == false) cleanup()

        if (waiter != null) throw PluginException(PluginException.BUSY)

        return suspendCancellableCoroutine { continuation ->
            waiter = continuation
            previous = expected
            observers = observe()
            continuation.invokeOnCancellation { release(continuation) }
            changed()
        }
    }

    /**
     * Has TalkBack say something no element shows. Text that is on the screen
     * belongs in a live region, which Android prefers over these events.
     */
    private fun announce(announcement: Announcement): ByteArray {
        val accessibility = manager ?: throw PluginException(PluginException.UNAVAILABLE)

        // Android refuses events while nothing listens.
        if (!accessibility.isEnabled) return byteArrayOf()

        if (announcement.assertive) accessibility.interrupt()

        val event = event()
        event.className = AccessibilityPlugin::class.java.name
        event.packageName = context.packageName
        event.text.add(announcement.text)
        accessibility.sendAccessibilityEvent(event)

        return byteArrayOf()
    }

    @Suppress("DEPRECATION")
    private fun event(): AccessibilityEvent =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            AccessibilityEvent(AccessibilityEvent.TYPE_ANNOUNCEMENT)
        } else {
            AccessibilityEvent.obtain(AccessibilityEvent.TYPE_ANNOUNCEMENT)
        }

    private fun settings(): AccessibilitySettings {
        val configuration = context.resources.configuration

        return AccessibilitySettings(
            screenReader = manager?.let { it.isEnabled && it.isTouchExplorationEnabled },
            reduceMotion = Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f,
            boldText = boldText(configuration),
            increaseContrast = increaseContrast(),
            textScale = configuration.fontScale.takeIf { it.isFinite() && it > 0f },
        )
    }

    private fun boldText(configuration: Configuration): Boolean? {
        if (Build.VERSION.SDK_INT < BOLD_TEXT_API) return null

        val added = configuration.fontWeightAdjustment

        // A device without the setting leaves the largest number there.
        return if (added == Configuration.FONT_WEIGHT_ADJUSTMENT_UNDEFINED) null else added >= BOLD_TEXT_WEIGHT
    }

    /** Standard contrast is zero, and medium and high are above it. */
    private fun increaseContrast(): Boolean? = if (Build.VERSION.SDK_INT < CONTRAST_API) null else uiMode?.let { it.contrast > 0f }

    /** Starts listening for every setting, and returns how to stop. */
    private fun observe(): List<() -> Unit> {
        val stops = mutableListOf<() -> Unit>()

        manager?.let { accessibility ->
            val listener = AccessibilityManager.TouchExplorationStateChangeListener { changed() }
            accessibility.addTouchExplorationStateChangeListener(listener)
            stops += { accessibility.removeTouchExplorationStateChangeListener(listener) }
        }

        val motion =
            object : ContentObserver(handler) {
                override fun onChange(selfChange: Boolean) = changed()
            }
        context.contentResolver.registerContentObserver(
            Settings.Global.getUriFor(Settings.Global.ANIMATOR_DURATION_SCALE),
            false,
            motion,
        )
        stops += { context.contentResolver.unregisterContentObserver(motion) }

        val text =
            object : ComponentCallbacks {
                override fun onConfigurationChanged(newConfig: Configuration) = changed()

                @Deprecated("Android stopped calling this")
                override fun onLowMemory() = Unit
            }
        context.registerComponentCallbacks(text)
        stops += { context.unregisterComponentCallbacks(text) }

        if (Build.VERSION.SDK_INT >= CONTRAST_API) {
            uiMode?.let { mode ->
                val listener = UiModeManager.ContrastChangeListener { changed() }
                mode.addContrastChangeListener(context.mainExecutor, listener)
                stops += { mode.removeContrastChangeListener(listener) }
            }
        }

        return stops
    }

    /**
     * Drops the listeners for a cancelled caller. The cancellation callback can
     * run off the main thread, so it only acts when this continuation is still
     * the one waiting.
     */
    private fun release(continuation: CancellableContinuation<ByteArray>) {
        val remove =
            Runnable {
                if (waiter === continuation) cleanup()
            }

        if (Looper.myLooper() == Looper.getMainLooper()) remove.run() else handler.post(remove)
    }

    /** Resumes the waiter once, and only when a setting actually differs. */
    private fun changed() {
        val pending = waiter ?: return
        val value = settings().encode()

        if (!value.contentEquals(previous)) {
            cleanup()
            pending.resume(value)
        }
    }

    private fun cleanup() {
        waiter = null
        previous = byteArrayOf()
        val stops = observers
        observers = listOf()
        stops.forEach { stop -> stop() }
    }
}
