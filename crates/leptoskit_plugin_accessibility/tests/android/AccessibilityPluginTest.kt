package dev.leptoskit.plugins.accessibility

import android.content.Context
import android.provider.Settings
import androidx.test.platform.app.InstrumentationRegistry
import dev.leptoskit.bridge.PluginException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.yield
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Wire fixtures match the Rust crate's golden bytes; the device's own settings are read, never changed. */
class AccessibilityPluginTest {
    private val context: Context
        get() = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun settingsMatchTheRustCratesBytes() {
        val settings =
            AccessibilitySettings(
                screenReader = true,
                reduceMotion = false,
                increaseContrast = true,
                reduceTransparency = false,
                textScale = 1.5f,
            )

        assertArrayEquals(GOLDEN, settings.encode())
        assertArrayEquals(ByteArray(SETTINGS_BYTES), AccessibilitySettings().encode())
        assertArrayEquals(GOLDEN, validateSettings(direct(GOLDEN)))
        validateSettings(direct(ByteArray(SETTINGS_BYTES)))

        val unknownFlag = GOLDEN.clone().also { it[4] = 3 }
        val negativeScale = GOLDEN.clone().also { it[23] = 0xbf.toByte() }

        for (bytes in listOf(unknownFlag, negativeScale, GOLDEN.copyOf(23), GOLDEN + 0)) {
            assertInvalid(PluginException.INVALID_ARGUMENT) { validateSettings(direct(bytes)) }
        }
    }

    @Test
    fun announcementsRefuseWhatRustRefuses() {
        assertEquals(Announcement("Hi", assertive = true), decodeAnnouncement(announcement(1, "Hi".toByteArray())))
        assertEquals(Announcement("Gespeichert ✓", assertive = false), decodeAnnouncement(announcement(0, "Gespeichert ✓".toByteArray())))

        for (invalid in listOf(
            direct(ByteArray(7)),
            announcement(0, byteArrayOf()),
            announcement(0, " \n".toByteArray()),
            announcement(2, "Hi".toByteArray()),
            announcement(0, byteArrayOf(-1)),
            announcement(0, "Hi".toByteArray(), length = 1),
            announcement(0, "Hi".toByteArray(), length = 3),
        )) {
            assertInvalid(PluginException.INVALID_ARGUMENT) { decodeAnnouncement(invalid) }
        }

        assertInvalid(PluginException.TOO_LARGE) { decodeAnnouncement(announcement(0, ByteArray(LONGEST + 1) { 'a'.code.toByte() })) }
        assertInvalid(PluginException.TOO_LARGE) { decodeAnnouncement(announcement(0, "Hi".toByteArray(), length = -1)) }
    }

    @Test
    fun aSnapshotIsWhatAndroidSaysAndCloseIsTerminal() =
        runBlocking {
            withContext(Dispatchers.Main) {
                val plugin = AccessibilityPlugin(context)
                val fields = ByteBuffer.wrap(plugin.invoke(0, direct(byteArrayOf()))).order(ByteOrder.LITTLE_ENDIAN)
                val animations = Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f)
                assertTrue(fields.int in 1..2)

                assertEquals(if (animations == 0f) 2 else 1, fields.int)
                assertTrue(fields.int in 0..2)
                assertTrue(fields.int in 0..2)
                assertEquals(0, fields.int)

                assertEquals(context.resources.configuration.fontScale, fields.float)
                assertFalse(fields.hasRemaining())

                // Succeeds with TalkBack on or off.
                assertEquals(0, plugin.invoke(2, announcement(0, "Hello".toByteArray())).size)
                assertEquals(0, plugin.invoke(2, announcement(1, "Hello".toByteArray())).size)
                assertCode(PluginException.INVALID_ARGUMENT) { plugin.invoke(0, direct(byteArrayOf(0))) }
                assertCode(PluginException.UNAVAILABLE) { plugin.invoke(3, direct(byteArrayOf())) }

                plugin.close()
                assertCode(PluginException.CANCELLED) { plugin.invoke(0, direct(byteArrayOf())) }
            }
        }

    @Test
    fun aWaitAnswersDifferentSettingsAtOnceAndEndsWithThePlugin() =
        runBlocking {
            withContext(Dispatchers.Main) {
                val plugin = AccessibilityPlugin(context)
                val current = plugin.invoke(0, direct(byteArrayOf()))
                // A caller that knew nothing hears the current settings at once.
                assertArrayEquals(current, plugin.invoke(1, direct(ByteArray(SETTINGS_BYTES))))

                coroutineScope {
                    val cancelled = async { plugin.invoke(1, direct(current)) }

                    yield()
                    assertCode(PluginException.BUSY) { plugin.invoke(1, direct(current)) }
                    cancelled.cancel()

                    yield()

                    val pending = async { plugin.invoke(1, direct(current)) }

                    yield()
                    assertTrue(pending.isActive)
                    plugin.close()
                    assertTrue(runCatching { pending.await() }.isFailure)
                }
            }
        }

    private fun announcement(
        urgency: Int,
        text: ByteArray,
        length: Int = text.size,
    ): ByteBuffer =
        ByteBuffer
            .allocateDirect(8 + text.size)
            .order(ByteOrder.LITTLE_ENDIAN)
            .putInt(urgency)
            .putInt(length)
            .put(text)
            .flip() as ByteBuffer

    private fun direct(bytes: ByteArray): ByteBuffer = ByteBuffer.allocateDirect(bytes.size).put(bytes).flip() as ByteBuffer

    private fun assertInvalid(
        code: Int,
        block: () -> Unit,
    ) {
        try {
            block()
            fail("expected plugin error $code")
        } catch (error: PluginException) {
            assertEquals(code, error.code)
        }
    }

    private suspend fun assertCode(
        code: Int,
        block: suspend () -> Unit,
    ) {
        try {
            block()
            fail("expected plugin error $code")
        } catch (error: PluginException) {
            assertEquals(code, error.code)
        }
    }

    private companion object {
        const val LONGEST = 4096

        /** `SOME` in the Rust crate's tests. */
        val GOLDEN =
            byteArrayOf(2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0xc0.toByte(), 0x3f)
    }
}
