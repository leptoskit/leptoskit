package dev.leptoskit.plugins.homewidgets

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Parcel
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.RemoteViews
import android.widget.TextView
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.leptoskit.bridge.PluginException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Exercises storage and wire validation without pinning a real app widget. */
@RunWith(AndroidJUnit4::class)
class HomeWidgetsPluginTest {
    @Test
    fun setGetClearAndCapabilityRoundTrip() =
        runBlocking {
            withContext(Dispatchers.Main) {
                val context = ApplicationProvider.getApplicationContext<android.content.Context>()
                val plugin = HomeWidgetsPlugin(context)
                try {
                    val capability = plugin.invoke(CAPABILITY, empty())
                    assertEquals(4, capability.size)
                    val flags =
                        ByteBuffer
                            .wrap(capability)
                            .order(ByteOrder.LITTLE_ENDIAN)
                            .int
                    assertEquals(1 or (1 shl 1) or (1 shl 2) or (1 shl 3), flags)

                    val snapshot = encodeSnapshot()
                    assertArrayEquals(byteArrayOf(), plugin.invoke(SET, buffer(snapshot)))
                    assertArrayEquals(snapshot, plugin.invoke(GET, buffer(kindOnly("status"))))
                    assertArrayEquals(byteArrayOf(), plugin.invoke(CLEAR, buffer(kindOnly("status"))))
                    expectError(PluginException.UNAVAILABLE) {
                        plugin.invoke(GET, buffer(kindOnly("status")))
                    }
                } finally {
                    plugin.close()
                }
            }
        }

    @Test
    fun malformedSnapshotsAreRejected() =
        runBlocking {
            withContext(Dispatchers.Main) {
                val context = ApplicationProvider.getApplicationContext<android.content.Context>()
                val plugin = HomeWidgetsPlugin(context)
                try {
                    expectError(PluginException.INVALID_ARGUMENT) {
                        plugin.invoke(SET, buffer(byteArrayOf(0, 0, 0, 1, 0)))
                    }
                    expectError(PluginException.INVALID_ARGUMENT) {
                        plugin.invoke(CAPABILITY, buffer(byteArrayOf(0)))
                    }
                    expectError(PluginException.INVALID_ARGUMENT) {
                        plugin.invoke(
                            SET,
                            buffer(encodeSnapshot(url = "javascript:alert(1)")),
                        )
                    }
                } finally {
                    plugin.close()
                }
            }
        }

    @Test
    fun installedReportsNoneForUnknownKind() =
        runBlocking {
            withContext(Dispatchers.Main) {
                val context = ApplicationProvider.getApplicationContext<android.content.Context>()
                val plugin = HomeWidgetsPlugin(context)
                try {
                    val installed =
                        ByteBuffer
                            .wrap(plugin.invoke(INSTALLED, buffer(kindOnly("definitely-missing-kind"))))
                            .order(ByteOrder.LITTLE_ENDIAN)
                            .int
                    assertEquals(INSTALLED_NONE, installed)
                } finally {
                    plugin.close()
                }
            }
        }

    @Test
    fun timelineQuickTileAndStoreHelpersRoundTrip() =
        runBlocking {
            withContext(Dispatchers.Main) {
                val context = ApplicationProvider.getApplicationContext<android.content.Context>()
                val plugin = HomeWidgetsPlugin(context)
                try {
                    val snapshot = encodeSnapshot(kind = "steps", title = "Steps", body = "5,000")
                    assertArrayEquals(byteArrayOf(), plugin.invoke(SET, buffer(snapshot)))
                    assertEquals("Steps", HomeWidgetsPlugin.readSnapshot(context, "steps")?.title)

                    val tile = encodeQuickTile()
                    assertArrayEquals(byteArrayOf(), plugin.invoke(SET_QUICK_TILE, buffer(tile)))
                    assertArrayEquals(tile, plugin.invoke(GET_QUICK_TILE, buffer(kindOnly("quick_capture"))))
                    val decoded = HomeWidgetsPlugin.readQuickTile(context, "quick_capture")
                    assertEquals("Capture", decoded?.label)
                    assertEquals(2, decoded?.state)

                    expectError(PluginException.UNAVAILABLE) {
                        plugin.invoke(GET_CONTROL, buffer(kindOnly("focus_mode")))
                    }
                } finally {
                    plugin.close()
                }
            }
        }

    @Test
    fun publishedWidgetsAreStoredAndCleared() =
        runBlocking {
            withContext(Dispatchers.Main) {
                val context = ApplicationProvider.getApplicationContext<Context>()
                val plugin = HomeWidgetsPlugin(context)
                try {
                    assertArrayEquals(byteArrayOf(), plugin.invoke(PUBLISH, buffer(WIDGET)))
                    val content = WidgetPublications.read(context, "status")!!
                    assertEquals("myapp://now", content.link)
                    assertEquals(1_800_000_000_000, content.changeAfter(0))

                    for (length in WIDGET.indices) {
                        expectError(PluginException.INVALID_ARGUMENT) {
                            plugin.invoke(PUBLISH, buffer(WIDGET.copyOf(length)))
                        }
                    }

                    plugin.invoke(CLEAR, buffer(kindOnly("status")))
                    assertNull(WidgetPublications.read(context, "status"))
                } finally {
                    plugin.close()
                }
            }
        }

    /** Inflates what a launcher would, from the resources the build generates. */
    @Test
    fun widgetsDrawFromTheGeneratedLayouts() =
        runBlocking {
            withContext(Dispatchers.Main) {
                val context = ApplicationProvider.getApplicationContext<Context>()
                val content = WidgetContent.decode(buffer(WIDGET))
                val views = WidgetViews(context, ComponentName(context, "Status"), content)
                val medium = content.pictureAt(0).layoutAt(WidgetPicture.MEDIUM)!!
                val drawn = inflate(context, views.root(medium), width = 320, height = 160)
                val texts =
                    drawn
                        .descendants()
                        .filterIsInstance<TextView>()
                        .map { it.text.toString() }
                        .toList()

                assertEquals(listOf("Recording \u2713", "5 min", "Open", "A longer line"), texts)
                val button = drawn.descendants().first { it.contentDescription == "Save the last 5 minutes" }
                val surface = (button as ViewGroup).getChildAt(0)
                assertTrue(button.hasOnClickListeners())
                assertTrue(
                    button.height >= 48 *
                        context.resources.displayMetrics.density
                            .toInt(),
                )
                assertEquals(button.width to button.height, surface.width to surface.height)
                // The first button has an icon and an edge, and the second neither.
                for (part in listOf("icon", "edge")) {
                    val shown =

                        drawn
                            .descendants()
                            .filter { it.id == id(context, part) }
                            .map { it.visibility }
                            .toList()
                    assertEquals(part, listOf(View.VISIBLE, View.GONE), shown)
                }
            }
        }

    @Test
    fun aFillingButtonInAColumnOnlyGrowsWider() =
        runBlocking {
            withContext(Dispatchers.Main) {
                val context = ApplicationProvider.getApplicationContext<Context>()
                val content = WidgetContent.decode(buffer(WIDGET))
                val views = WidgetViews(context, ComponentName(context, "Status"), content)
                val save = WidgetNode.Button(true, "save", "Save", "Save", null, false, "", null, null, null)
                val open = WidgetNode.Button(false, "open", "Open", "Open", null, false, "", null, null, null)
                val column = WidgetNode.Stack(false, false, 0, 0, listOf(save, open))
                val drawn = inflate(context, views.root(column), width = 160, height = 160)
                val (wide, narrow) =

                    drawn.descendants().filter { it.id == id(context, "button") }.toList()

                assertEquals(narrow.height, wide.height)
                assertTrue(wide.width > narrow.width)
            }
        }

    /** A launcher refuses views nested deeper than it allows. */
    @Test
    fun theDeepestLayoutReachesALauncher() =
        runBlocking {
            withContext(Dispatchers.Main) {
                val context = ApplicationProvider.getApplicationContext<Context>()
                val content = WidgetContent.decode(buffer(WIDGET))
                val views = WidgetViews(context, ComponentName(context, "Status"), content)
                val text: WidgetNode = WidgetNode.Text(false, "deep", WidgetTextStyle.BODY, null, 1)
                val deepest =
                    (1..7).fold(text) { child, _ -> WidgetNode.Stack(false, false, 4, 0, listOf(child)) }
                val parcel = Parcel.obtain()

                try {
                    views.root(deepest).writeToParcel(parcel, 0)
                    parcel.setDataPosition(0)
                    val drawn = inflate(context, RemoteViews(parcel), width = 160, height = 160)
                    assertTrue(drawn.descendants().any { it is TextView && it.text == "deep" })
                } finally {
                    parcel.recycle()
                }
            }
        }

    @Test
    fun pressesWaitForTheApp() =
        runBlocking {
            withContext(Dispatchers.Main) {
                val context = ApplicationProvider.getApplicationContext<Context>()
                val plugin = HomeWidgetsPlugin(context)
                val provider = object : LeptosKitWidgetProvider("status") {}
                val press = { button: String ->
                    provider.onReceive(
                        context,
                        Intent(LeptosKitWidgetProvider.ACTION_PRESS)
                            .setData(Uri.fromParts("leptoskit-widget", button, null)),
                    )
                }
                val expected = { button: String -> kindOnly("status") + kindOnly(button) + ByteArray(4) }
                try {
                    // Pressed while nothing was listening.
                    press("save.5")
                    assertArrayEquals(expected("save.5"), plugin.invoke(NEXT_PRESS, empty()))

                    // Pressed while the app waits for one.
                    val next = async(start = CoroutineStart.UNDISPATCHED) { plugin.invoke(NEXT_PRESS, empty()) }
                    press("open")
                    assertArrayEquals(expected("open"), next.await())
                } finally {
                    plugin.close()
                }
            }
        }

    private fun id(
        context: Context,
        name: String,
    ): Int = context.resources.getIdentifier("lk_widget_$name", "id", context.packageName)

    private fun inflate(
        context: Context,
        views: RemoteViews,
        width: Int,
        height: Int,
    ): View {
        val density = context.resources.displayMetrics.density
        val (across, down) = listOf(width, height).map { (it * density).toInt() }
        val parent = FrameLayout(context)
        val drawn = views.apply(context, parent)
        parent.addView(drawn)
        parent.measure(
            View.MeasureSpec.makeMeasureSpec(across, View.MeasureSpec.EXACTLY),
            View.MeasureSpec.makeMeasureSpec(down, View.MeasureSpec.EXACTLY),
        )
        parent.layout(0, 0, across, down)

        return drawn
    }

    private fun View.descendants(): Sequence<View> =
        sequence {
            yield(this@descendants)
            val group = this@descendants as? ViewGroup ?: return@sequence

            for (index in 0 until group.childCount) yieldAll(group.getChildAt(index).descendants())
        }

    private suspend fun expectError(
        code: Int,
        block: suspend () -> Unit,
    ) {
        try {
            block()
            fail("expected PluginException($code)")
        } catch (error: PluginException) {
            assertEquals(code, error.code)
        }
    }

    private companion object {
        const val CAPABILITY = 0
        const val SET = 1
        const val GET = 2
        const val CLEAR = 3
        const val INSTALLED = 5
        const val GET_CONTROL = 9
        const val SET_QUICK_TILE = 11
        const val GET_QUICK_TILE = 12
        const val INSTALLED_NONE = 1
        const val PUBLISH = 13
        const val NEXT_PRESS = 14

        /** `tests/widget.hex`, which the Rust and Swift tests read too. */
        val WIDGET =
            (
                "01000000060000007374617475730b0000006d796170703a2f2f6e6f7701000000ffe8ecff5c2128" +
                    "ff02000000000000000000000002000000000000000200000000000000090000005265636f726469" +
                    "6e670000000000000000010000000000000001000000000000000000000009000000000000000300" +
                    "00000100000001000000060000000200000005000000030000000000000000000000030000000100" +
                    "0000331219fffff1f4ff02000000010000000d0000005265636f7264696e6720e29c930100000000" +
                    "00000001000000000000000600000001000000050000000100000006000000736176652e35050000" +
                    "0035206d696e170000005361766520746865206c6173742035206d696e7574657305000000000000" +
                    "000000000001000000331219fffff1f4ff01000000ffe8ecff5c2128ff01000000331219fffff1f4" +
                    "ff0500000000000000040000006f70656e040000004f70656e0000000000000000010000000b0000" +
                    "006d796170703a2f2f6e6f7700000000000000000000000002000000000000000d00000041206c6f" +
                    "6e676572206c696e650000000001000000331219fffff1f4ff030000000100000004000000000000" +
                    "00a401000001000000331219fffff1f4ff00d2496b00000000010000000000000002000000000000" +
                    "00120000004e6f742075706461746564206c6174656c7900000000000000000100000000000000"
            ).chunked(2).map { it.toInt(16).toByte() }.toByteArray()

        fun empty(): ByteBuffer = ByteBuffer.allocate(0)

        fun buffer(bytes: ByteArray): ByteBuffer = ByteBuffer.wrap(bytes)

        fun kindOnly(kind: String): ByteArray = lengthPrefixed(kind)

        fun encodeQuickTile(
            id: String = "quick_capture",
            label: String = "Capture",
            subtitle: String = "Ready",
            iconName: String = "ic_capture",
            state: Int = 2,
            actionId: String = "open_capture",
        ): ByteArray {
            val out = ArrayList<Byte>()

            fun appendU32(value: Int) {
                out.addAll(
                    ByteBuffer
                        .allocate(4)
                        .order(ByteOrder.LITTLE_ENDIAN)
                        .putInt(value)
                        .array()
                        .toList(),
                )
            }

            fun append(value: String) {
                val utf8 = value.toByteArray(Charsets.UTF_8)
                appendU32(utf8.size)
                out.addAll(utf8.toList())
            }
            appendU32(1)
            append(id)
            append(label)
            append(subtitle)
            append(iconName)
            appendU32(state)
            append(actionId)

            return out.toByteArray()
        }

        fun encodeSnapshot(
            kind: String = "status",
            family: Int = 2,
            title: String = "Inbox",
            body: String = "3 unread",
            url: String = "myapp://inbox",
        ): ByteArray {
            val out = ArrayList<Byte>()

            fun append(value: String) {
                val utf8 = value.toByteArray(Charsets.UTF_8)
                val length =
                    ByteBuffer
                        .allocate(4)
                        .order(ByteOrder.LITTLE_ENDIAN)
                        .putInt(utf8.size)
                        .array()
                out.addAll(length.toList())
                out.addAll(utf8.toList())
            }
            append(kind)
            out.addAll(
                ByteBuffer
                    .allocate(4)
                    .order(ByteOrder.LITTLE_ENDIAN)
                    .putInt(family)
                    .array()
                    .toList(),
            )
            append(title)
            append(body)
            append(url)

            return out.toByteArray()
        }

        fun lengthPrefixed(value: String): ByteArray {
            val utf8 = value.toByteArray(Charsets.UTF_8)

            return ByteBuffer
                .allocate(4 + utf8.size)
                .order(ByteOrder.LITTLE_ENDIAN)
                .putInt(utf8.size)
                .put(utf8)
                .array()
        }
    }
}
