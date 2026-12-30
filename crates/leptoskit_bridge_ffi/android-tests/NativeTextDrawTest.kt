package dev.leptoskit.mobile

import android.app.Presentation
import android.content.Context
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.Rect
import android.graphics.drawable.ColorDrawable
import android.hardware.display.DisplayManager
import android.media.ImageReader
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.TextView
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import kotlin.math.ceil
import kotlin.math.roundToInt

/**
 * Text draws on the lines layout measured, shows the ink that reaches past its
 * line boxes as CSS does, and grows its lines with the user's font scale.
 *
 * On a Solana Seeker with text at 1.15, Reapers lost the last letter of
 * "Ambush", the descenders of "Singled Out" and the bottom of small labels.
 */
class NativeTextDrawTest {
    /**
     * "jaguar" starts left of its origin, so its ink is wider than its
     * advances. Text with a line height lays out through a line breaker, which
     * wrapped its last glyph when the view broke lines by glyph bounds.
     */
    @Test
    fun aFitContentWordKeepsItsLastGlyphOnItsLine() =
        onMain {
            for (word in listOf("jaguar", "Ambush", "fjord", "Wolf")) {
                for (kind in listOf("text", "button")) {
                    for (lineHeight in listOf(null, 48)) {
                        val style = JSONObject().put("text", word).put("font_size", 40)

                        if (lineHeight != null) style.put("line_height", JSONObject().put("fixed", lineHeight))
                        val scene = Scene(context(1f), style, kind = kind)
                        val layout = checkNotNull(scene.text.layout)
                        val lines = (0 until layout.lineCount).map { word.substring(layout.getLineStart(it), layout.getLineEnd(it)) }

                        assertEquals("the $kind's lines in the ${scene.frame.width()} px its word measured", listOf(word), lines)
                    }
                }
            }
        }

    @Test
    fun inkBelowATightLineIsDrawn() =
        onMain {
            for (kind in listOf("text", "button")) {
                for (container in listOf("view", "pressable", "scroll_view")) {
                    for (radius in listOf(0, 4)) {
                        val style =
                            JSONObject()
                                .put("text", "g")
                                .put("font_size", 40)
                                .put("line_height", JSONObject().put("fixed", 30))
                                .put("color", BLACK)

                        if (radius > 0) style.put("corner_radius", radius)
                        val scene = Scene(context(1f), style, kind = kind, container = container)
                        val ink = scene.ink()
                        val glyph = scene.glyphs("g")
                        val case = "$kind with radius $radius in a $container"

                        assertTrue("$case: the descender reaches past its line", glyph.bottom > scene.frame.bottom)
                        assertEquals("$case: the bottom of the ink", glyph.bottom.toFloat(), ink.bottom.toFloat(), 1f)
                        assertEquals("$case: the height of the ink", glyph.height().toFloat(), ink.height().toFloat(), 2f)
                    }
                }
            }
        }

    @Test
    fun descendersSurviveTheLineHeightAppsShip() =
        onMain {
            // "Singled Out" in Reapers: 40 on 38, at the Seeker's font scale.
            for (fontScale in FONT_SCALES) {
                val style =
                    JSONObject()
                        .put("text", "g")
                        .put("font_size", 40)
                        .put("line_height", JSONObject().put("fixed", 38))
                        .put("color", BLACK)
                val scene = Scene(context(fontScale), style)

                assertEquals(
                    "the bottom of the ink at $fontScale",
                    scene.glyphs("g").bottom.toFloat(),
                    scene.ink().bottom.toFloat(),
                    1f,
                )
            }
        }

    @Test
    fun inkLeftOfTheFirstGlyphsOriginIsDrawn() =
        onMain {
            val style = JSONObject().put("text", "j").put("font_size", 80).put("color", BLACK)
            val scene = Scene(context(1f), style)
            val glyph = scene.glyphs("j")
            assumeTrue("the system font's j starts left of its origin", glyph.left < scene.frame.left - 1)

            assertEquals(glyph.left.toFloat(), scene.ink().left.toFloat(), 1f)
        }

    /**
     * A window draws each view through its own render node, which clips as a
     * software canvas does not: an outline cuts nothing there. The window is on
     * a display of the test's own, so the device's screen does not change.
     */
    @Test
    fun onAScreenOnlyClippingViewsCutInk() {
        val style =
            JSONObject()
                .put("text", "g")
                .put("font_size", 40)
                .put("line_height", JSONObject().put("fixed", 30))
                .put("color", BLACK)

        onDisplay { show ->
            val open = show { Scene(it, style, container = "view", fits = true) }
            assertEquals(
                "a plain view shows it",
                open.scene
                    .glyphs("g")
                    .bottom
                    .toFloat(),
                open.ink.bottom.toFloat(),
                1f,
            )

            val cut = show { Scene(it, style, container = "view", clip = true, fits = true) }
            assertTrue("a clipping view cuts it at its edge", cut.ink.bottom in 1..cut.scene.container.bottom)

            val viewport = show { Scene(it, style, container = "scroll_view", fits = true) }
            assertTrue("a scroll view cuts it at its viewport", viewport.ink.bottom in 1..viewport.scene.container.bottom)
        }
    }

    /** Layout reserves the padding around a label's text, and the label draws inside it. */
    @Test
    fun paddedTextStartsInsideItsPadding() =
        onMain {
            val style = JSONObject().put("text", "HI").put("font_size", 20).put("color", BLACK)
            val insets =
                JSONObject()
                    .put("top", 6)
                    .put("right", 10)
                    .put("bottom", 2)
                    .put("left", 20)
            val bare = Scene(context(1f), style).ink()
            val scene = Scene(context(1f), JSONObject(style.toString()).put("content_insets", insets))
            val padded = scene.ink()
            val density = scene.text.resources.displayMetrics.density

            assertEquals("the left of the ink", bare.left + 20 * density, padded.left.toFloat(), 1f)
            assertEquals("the top of the ink", bare.top + 6 * density, padded.top.toFloat(), 1f)
            assertEquals("the lines", 1, checkNotNull(scene.text.layout).lineCount)
        }

    @Test
    fun lineHeightsGrowWithTheFontScaleExactlyAsFontSizesDo() =
        onMain {
            for (fontScale in FONT_SCALES) {
                for (size in listOf(9f, 16f, 40f)) {
                    val context = context(fontScale)
                    val metrics = context.resources.displayMetrics
                    val style =
                        JSONObject()
                            .put("text", LINES)
                            .put("font_size", size.toDouble())
                            .put("line_height", JSONObject().put("relative", 1.25))
                    val scene = Scene(context, style)
                    val grown = scene.text.textSize / (size * metrics.density)
                    val line = size * 1.25f * metrics.density * grown
                    val case = "$size points at a font scale of $fontScale"

                    if (fontScale > 1f && size < 40f) assertTrue("$case grows", grown > 1.01f)
                    assertEquals(
                        "$case: the drawn lines",
                        (LINE_COUNT * line).roundToInt().toFloat(),
                        checkNotNull(scene.text.layout).height.toFloat(),
                        1f,
                    )
                    assertEquals("$case: the measured lines", LINE_COUNT * line, scene.measured[1] * metrics.density, 1f)
                }
            }
        }

    /**
     * One text widget in a container in the viewport, laid out in the frame
     * layout gives it: the size [NativeTextMeasurer] measures, snapped outward
     * to pixels. With [fits] the container is exactly that large.
     */
    private class Scene(
        context: Context,
        private val style: JSONObject,
        kind: String = "text",
        container: String = "view",
        clip: Boolean = false,
        fits: Boolean = false,
    ) {
        val root = FrameLayout(context)
        private val value = style.getString("text")
        private val metrics = context.resources.displayMetrics

        /** The logical width and height layout reserves. */
        val measured: FloatArray
        val text: TextView
        val container: Rect
        val frame: Rect

        init {
            val size = style.getDouble("font_size").toFloat()
            val height =
                style.optJSONObject("line_height")?.let {
                    if (it.has("fixed")) it.getDouble("fixed") else it.getDouble("relative") * size
                }
            measured = measure(NativeTextMeasurer(metrics), value, size, (height ?: 0.0).toFloat())
            val inset = if (fits) 0.0 else INSET
            val outer = Rect(0, 0, 0, 0)
            val widest = if (fits) measured[0].toDouble() else VIEWPORT
            val tallest = if (fits) measured[1].toDouble() else VIEWPORT
            val props = JSONObject()
            val padding = style.optJSONObject("content_insets")?.let(ContentInsets::fromJson)
            val width = measured[0] + (padding?.let { it.left + it.right } ?: 0.0)
            val tall = measured[1] + (padding?.let { it.top + it.bottom } ?: 0.0)

            if (clip) props.put("clip", true)
            val mutations =
                listOf(
                    RenderMutation.Create(1, "view", WidgetProps.fromJson(JSONObject())),
                    RenderMutation.Create(2, container, WidgetProps.fromJson(props)),
                    RenderMutation.Create(3, kind, WidgetProps.fromJson(style)),
                    RenderMutation.UpdateLayout(1, 0.0, 0.0, 2 * VIEWPORT, 2 * VIEWPORT),
                    RenderMutation.UpdateLayout(2, INSET, INSET, widest, tallest),
                    RenderMutation.UpdateLayout(3, inset, inset, width, tall),
                    RenderMutation.InsertChild(1, 2, 0),
                    RenderMutation.InsertChild(2, 3, 0),
                )
            NativeWidgetRenderer(root, { _, _, _ -> }).render(RenderBatch(1, mutations))

            val side = ceil(2 * VIEWPORT * metrics.density).toInt()
            val exact = View.MeasureSpec.makeMeasureSpec(side, View.MeasureSpec.EXACTLY)
            root.measure(exact, exact)
            root.layout(0, 0, side, side)
            text = checkNotNull(root.findViewWithTag<TextView>(3L))
            frame = Rect(0, 0, text.width, text.height).also { root.offsetDescendantRectToMyCoords(text, it) }
            val holder = checkNotNull(root.findViewWithTag<View>(2L))
            outer.set(0, 0, holder.width, holder.height)
            root.offsetDescendantRectToMyCoords(holder, outer)
            this.container = outer
        }

        /** Where [characters] at the start of the text have ink, from their outlines rather than from drawing. */
        fun glyphs(characters: String): Rect {
            val layout = checkNotNull(text.layout)
            val bounds = Rect()
            text.paint.getTextBounds(characters, 0, characters.length, bounds)
            bounds.offset(
                frame.left + (layout.getLineLeft(0)).roundToInt(),
                frame.top + text.totalPaddingTop + layout.getLineBaseline(0),
            )

            return bounds
        }

        /** Where the scene draws anything. */
        fun ink(): Rect {
            val bitmap = Bitmap.createBitmap(root.width, root.height, Bitmap.Config.ARGB_8888)
            bitmap.eraseColor(Color.WHITE)
            root.draw(Canvas(bitmap))

            return dark(bitmap).also { bitmap.recycle() }
        }
    }

    private class Shown(
        val scene: Scene,
        val ink: Rect,
    )

    /** Shows scenes in a window on a private display, and reads back what the window drew. */
    private fun onDisplay(block: (show: ((Context) -> Scene) -> Shown) -> Unit) {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val metrics = context.resources.displayMetrics
        val side = ceil(2 * VIEWPORT * metrics.density).toInt()
        val reader = ImageReader.newInstance(side, side, PixelFormat.RGBA_8888, 2)
        val display =
            checkNotNull(context.getSystemService(DisplayManager::class.java))
                .createVirtualDisplay("text", side, side, metrics.densityDpi, reader.surface, 0)
        var presentation: Presentation? = null

        try {
            onMain {
                presentation =
                    Presentation(context, display.display).apply {
                        checkNotNull(window).setBackgroundDrawable(ColorDrawable(Color.WHITE))
                        show()
                    }
            }
            block { make ->
                var scene: Scene? = null
                onMain {
                    val window = checkNotNull(presentation)
                    scene = make(window.context).also { window.setContentView(it.root, ViewGroup.LayoutParams(side, side)) }
                }
                Shown(checkNotNull(scene), settled(reader, side))
            }
        } finally {
            onMain { presentation?.dismiss() }
            display.release()
            reader.close()
        }
    }

    /** The ink of the last frame, once half a second passes without another. */
    private fun settled(
        reader: ImageReader,
        side: Int,
    ): Rect {
        var ink = Rect()
        val end = SystemClock.uptimeMillis() + FRAMES_TIMEOUT_MS
        var last = SystemClock.uptimeMillis()

        while (SystemClock.uptimeMillis() < end && (ink.isEmpty || SystemClock.uptimeMillis() - last < SETTLE_MS)) {
            val image = reader.acquireLatestImage()

            if (image == null) {
                SystemClock.sleep(POLL_MS)
                continue
            }
            val plane = image.planes[0]
            val bitmap = Bitmap.createBitmap(plane.rowStride / plane.pixelStride, side, Bitmap.Config.ARGB_8888)
            bitmap.copyPixelsFromBuffer(plane.buffer)
            image.close()
            ink = dark(bitmap)
            bitmap.recycle()
            last = SystemClock.uptimeMillis()
        }

        return ink
    }

    private fun context(fontScale: Float): Context {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val configuration = Configuration(context.resources.configuration).apply { this.fontScale = fontScale }

        return context.createConfigurationContext(configuration)
    }

    private fun onMain(block: () -> Unit) {
        var result: Result<Unit>? = null
        InstrumentationRegistry.getInstrumentation().runOnMainSync { result = runCatching(block) }

        checkNotNull(result).getOrThrow()
    }

    private companion object {
        /** Opaque black, as red, green, blue and alpha bytes. */
        const val BLACK = 0x000000ffL

        /** The lightest red that counts as ink on white; antialiased edges are lighter. */
        const val FAINT = 191
        const val FRAMES_TIMEOUT_MS = 5_000L
        const val SETTLE_MS = 500L
        const val POLL_MS = 20L
        const val OPAQUE = 255
        const val VIEWPORT = 120.0
        const val INSET = 30.0
        const val LINES = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj"
        const val LINE_COUNT = 10

        /** The default, the Seeker's, and one large enough to scale sizes unevenly from Android 14. */
        val FONT_SCALES = listOf(1f, 1.15f, 2f)

        /** Where black text on white has ink. */
        fun dark(bitmap: Bitmap): Rect {
            val pixels = IntArray(bitmap.width * bitmap.height)
            bitmap.getPixels(pixels, 0, bitmap.width, 0, 0, bitmap.width, bitmap.height)
            val ink = Rect()

            pixels.forEachIndexed { index, pixel ->
                val x = index % bitmap.width
                val y = index / bitmap.width

                if (Color.alpha(pixel) == OPAQUE && Color.red(pixel) < FAINT) ink.union(Rect(x, y, x + 1, y + 1))
            }

            return ink
        }

        fun measure(
            measurer: NativeTextMeasurer,
            text: String,
            size: Float,
            lineHeight: Float,
        ): FloatArray = measurer.measure(text.toByteArray(), size, 400, -1, -1f, false, lineHeight)
    }
}
