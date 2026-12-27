package dev.leptoskit.mobile

import android.content.Context
import android.content.res.Configuration
import android.os.Build
import android.text.Layout
import android.view.View
import android.widget.FrameLayout
import android.widget.TextView
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.ceil

/**
 * Layout sizes every label with [NativeTextMeasurer], and the renderer's
 * `TextView` draws it in that frame, so the two must agree or text is clipped.
 * A sentence wider than its box was once measured as a single line, and every
 * paragraph on a Solana Seeker showed only its first line.
 */
class NativeTextMeasurerTest {
    @Test
    fun aSentenceWiderThanItsBoxWraps() {
        val measurer = NativeTextMeasurer(context().resources.displayMetrics)
        val line = measurer.measure(SENTENCE.toByteArray(), SIZE, REGULAR, SYSTEM_FACE, UNBOUNDED, false, FONT_LINE)
        val box = line[0] / 3
        val wrapped = measurer.measure(SENTENCE.toByteArray(), SIZE, REGULAR, SYSTEM_FACE, box, false, FONT_LINE)

        // Text layout rounds glyph advances per device density; a sub-pixel
        // overshoot is rounding, not a wrap failure, so allow one pixel.
        assertTrue(
            "the wrapped sentence fits its box: ${wrapped[0]} > $box",
            wrapped[0] <= box + 1f,
        )
        assertTrue(
            "a sentence three times its box's width takes three lines: ${wrapped[1]} < 3 × ${line[1]}",
            wrapped[1] >= 3 * line[1],
        )
    }

    @Test
    fun theNarrowestBoxIsTheWidestWord() {
        val measurer = NativeTextMeasurer(context().resources.displayMetrics)
        val line = measurer.measure(SENTENCE.toByteArray(), SIZE, REGULAR, SYSTEM_FACE, UNBOUNDED, false, FONT_LINE)
        val widest =
            SENTENCE.split(' ').maxOf { word ->
                measurer.measure(word.toByteArray(), SIZE, REGULAR, SYSTEM_FACE, UNBOUNDED, false, FONT_LINE)[0]
            }
        val narrowest = measurer.measure(SENTENCE.toByteArray(), SIZE, REGULAR, SYSTEM_FACE, WIDEST_WORD, false, FONT_LINE)

        assertEquals(widest, narrowest[0], 1f)
        assertTrue("one word to a line: ${narrowest[1]} <= ${line[1]}", narrowest[1] > line[1])
    }

    @Test
    fun eachTextViewNeedsTheFrameItWasMeasuredTo() =
        onMain {
            val density = context().resources.displayMetrics.density
            val measurer = NativeTextMeasurer(context().resources.displayMetrics)

            for ((weight, cssWeight) in listOf("regular" to REGULAR, "bold" to BOLD)) {
                val view = text(weight)

                for (box in listOf(UNBOUNDED, 120f, 200f, 319f)) {
                    val size = measurer.measure(SENTENCE.toByteArray(), SIZE, cssWeight, SYSTEM_FACE, box, false, FONT_LINE)
                    // The renderer snaps each frame outward to whole pixels.
                    val width = ceil(size[0] * density).toInt()
                    val height = ceil(size[1] * density).toInt()
                    view.measure(
                        View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
                        View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED),
                    )

                    assertEquals(
                        "$weight text measured in a box $box wide, drawn $width px wide",
                        height.toFloat(),
                        view.measuredHeight.toFloat(),
                        1f,
                    )
                }
            }
        }

    /** Android draws every text view heavier for someone who turned on bold text, so that is what layout must measure. */
    @Test
    fun boldTextIsMeasuredAsItIsDrawn() =
        onMain {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                val setting = Configuration(context().resources.configuration).apply { fontWeightAdjustment = BOLD - REGULAR }
                val bold = context().createConfigurationContext(setting)

                fun width(context: Context) =
                    NativeTextMeasurer(context.resources)
                        .measure(SENTENCE.toByteArray(), SIZE, REGULAR, SYSTEM_FACE, UNBOUNDED, false, FONT_LINE)[0]

                val drawn = Layout.getDesiredWidth(SENTENCE, text("regular", bold).paint)
                assertEquals(drawn / bold.resources.displayMetrics.density, width(bold), 1f)
                assertTrue("bold text is wider: ${width(bold)} <= ${width(context())}", width(bold) > width(context()))
            }
        }

    /** The text view the renderer makes for a text node. */
    private fun text(
        weight: String,
        context: Context = context(),
    ): TextView {
        val root = FrameLayout(context)
        val renderer = NativeWidgetRenderer(root, { _, _, _ -> })
        val props = JSONObject().put("text", SENTENCE).put("font_size", SIZE.toDouble()).put("font_weight", weight)
        renderer.render(RenderBatch(1, listOf(RenderMutation.Create(1, "text", WidgetProps.fromJson(props)))))

        return (0 until root.childCount).map(root::getChildAt).filterIsInstance<TextView>().single()
    }

    private fun context() = InstrumentationRegistry.getInstrumentation().targetContext

    private fun onMain(block: () -> Unit) {
        var result: Result<Unit>? = null
        InstrumentationRegistry.getInstrumentation().runOnMainSync { result = runCatching(block) }

        checkNotNull(result).getOrThrow()
    }

    private companion object {
        // Reapers' threshold tagline, which a Seeker showed as one clipped line.
        const val SENTENCE =
            "The dead market did not stay dead. What it left behind still drifts between worlds, and someone has to bring it in."
        const val SIZE = 16f
        const val REGULAR = 400
        const val BOLD = 700
        const val UNBOUNDED = -1f
        const val WIDEST_WORD = -2f
        const val SYSTEM_FACE = -1

        /** Lines at the font's own height. */
        const val FONT_LINE = 0f
    }
}
