package dev.leptoskit.mobile

import android.content.res.Configuration
import android.content.res.Resources
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.fonts.FontStyle
import android.os.Build
import android.text.BoringLayout
import android.text.Layout
import android.text.SpannableString
import android.text.Spanned
import android.text.StaticLayout
import android.text.TextDirectionHeuristic
import android.text.TextDirectionHeuristics
import android.text.TextPaint
import android.text.style.LineHeightSpan
import android.util.DisplayMetrics
import android.util.TypedValue
import android.widget.TextView
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.roundToInt

/** The CSS weight a render transaction names, from 100 to 900. */
internal fun cssWeight(name: String?): Int =
    when (name) {
        "thin" -> 100
        "extra_light" -> 200
        "light" -> 300
        "medium" -> 500
        "semibold" -> 600
        "bold" -> 700
        "extra_bold" -> 800
        "black" -> 900
        else -> 400
    }

/**
 * The default family at CSS [weight]. Android 9 and later draw the nearest
 * weight the system font has; earlier releases have only regular and bold,
 * so semibold and heavier draw bold.
 */
internal fun nativeTypeface(weight: Int): Typeface =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        Typeface.create(Typeface.DEFAULT, weight, false)
    } else {
        Typeface.defaultFromStyle(if (weight >= SEMIBOLD) Typeface.BOLD else Typeface.NORMAL)
    }

private const val SEMIBOLD = 600

/** How much heavier than the app asks for a text view draws, for someone who turned on bold text. */
internal fun boldText(configuration: Configuration): Int {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return 0
    val heavier = configuration.fontWeightAdjustment

    return if (heavier == Configuration.FONT_WEIGHT_ADJUSTMENT_UNDEFINED) 0 else heavier
}

/** The typeface a text view given this one draws in when text is [heavier] than usual. */
internal fun Typeface.heavier(heavier: Int): Typeface =
    if (heavier == 0 || Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
        this
    } else {
        Typeface.create(this, (weight + heavier).coerceIn(FontStyle.FONT_WEIGHT_MIN, FontStyle.FONT_WEIGHT_MAX), isItalic)
    }

/**
 * Sets every line to [height] pixels with its glyphs centered in it, as CSS's
 * `line-height` does: the extra space, or the overlap, is split above and
 * below. Line bottoms are rounded from the text's top, so `n` lines are
 * exactly `n * height` tall, rounded once, which is what layout reserved.
 */
internal class ExactLineHeightSpan(
    private val height: Float,
) : LineHeightSpan {
    override fun chooseHeight(
        text: CharSequence,
        start: Int,
        end: Int,
        spanstartv: Int,
        lineHeight: Int,
        fm: Paint.FontMetricsInt,
    ) {
        // `lineHeight` is this line's top, in pixels from the text's top.
        val line = ((lineHeight - spanstartv) / height).roundToInt()
        val target = ((line + 1) * height).roundToInt() - (line * height).roundToInt()
        val above = (target - (fm.descent - fm.ascent)) / 2
        fm.ascent -= above
        fm.descent = fm.ascent + target
        fm.top = fm.ascent
        fm.bottom = fm.descent
    }

    companion object {
        /** [text] with every line [height] pixels tall, or unchanged without a height. */
        fun lined(
            text: String,
            height: Float?,
        ): CharSequence {
            if (height == null || text.isEmpty()) return text

            return SpannableString(text).apply {
                setSpan(ExactLineHeightSpan(height), 0, text.length, Spanned.SPAN_INCLUSIVE_INCLUSIVE)
            }
        }
    }
}

/**
 * Everything that decides where text breaks and how tall its lines are. The
 * measurer lays text out with it and the renderer draws text with it, so the
 * two cannot disagree: a view that broke its lines differently could need a
 * line more than its frame holds, and would lose it.
 *
 * Lines break by glyph advances, as CSS breaks them. Since Android 15 a text
 * view breaks by glyph bounds unless told otherwise, so a word whose ink
 * reaches past its advances would wrap its last glyph in the box it was
 * measured for.
 */
internal object NativeTextLayout {
    private const val BREAK_STRATEGY = Layout.BREAK_STRATEGY_SIMPLE
    private const val HYPHENATION = Layout.HYPHENATION_FREQUENCY_NONE

    /** The pixels [size] logical points of font size draw at, in the user's font scale. */
    fun fontSize(
        size: Float,
        metrics: DisplayMetrics,
    ): Float = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, size, metrics)

    /**
     * The pixels a line of [height] logical points takes in text of [size].
     * It grows with the font scale by the factor the text itself does, as
     * [TextView.setLineHeight] grows one given in scaled points. From Android
     * 14 that factor depends on the size, so scaling the height as a size of
     * its own would change the space between lines.
     */
    fun lineHeight(
        height: Float,
        size: Float,
        metrics: DisplayMetrics,
    ): Float = if (size > 0f) height * (fontSize(size, metrics) / size) else height * metrics.density

    /** Lays [text] out in [width] pixels as a text view given [apply] would. */
    fun layout(
        text: CharSequence,
        paint: TextPaint,
        width: Int,
        direction: TextDirectionHeuristic,
    ): Layout =
        StaticLayout.Builder
            .obtain(text, 0, text.length, paint, width)
            .setIncludePad(false)
            .setTextDirection(direction)
            .setBreakStrategy(BREAK_STRATEGY)
            .setHyphenationFrequency(HYPHENATION)
            .apply {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) setUseLineSpacingFromFallbacks(true)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM) setUseBoundsForWidth(false)
            }.build()

    /** Makes [view] lay its text out as [layout] does. Unchanged settings are not set: each lays the view out again. */
    fun apply(view: TextView) {
        if (view.includeFontPadding) view.includeFontPadding = false
        if (view.breakStrategy != BREAK_STRATEGY) view.breakStrategy = BREAK_STRATEGY
        if (view.hyphenationFrequency != HYPHENATION) view.hyphenationFrequency = HYPHENATION

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P && !view.isFallbackLineSpacing) view.isFallbackLineSpacing = true
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM && view.useBoundsForWidth) view.useBoundsForWidth = false
    }

    /**
     * Draws a label's laid-out text where [TextView] does, without clipping it
     * to the view: CSS shows the ink that reaches past a line's box, such as a
     * descender below a tight line or an overhang left of the first glyph.
     * Returns false before the view has a layout to draw.
     */
    fun draw(
        view: TextView,
        canvas: Canvas,
    ): Boolean {
        val layout = view.layout ?: return false
        val paint = view.paint
        paint.color = view.currentTextColor
        paint.drawableState = view.drawableState

        canvas.save()
        canvas.translate(view.compoundPaddingLeft.toFloat(), view.totalPaddingTop.toFloat())
        layout.draw(canvas)
        canvas.restore()

        return true
    }
}

/**
 * Measures the shared tree's text with the typeface and size [NativeWidgetProps]
 * draws it with, so layout gives each label and button the width Android needs.
 * The native library calls [measure] by name on whichever thread lays out.
 *
 * Every changed label is measured once per relayout, so a frame that rewrites a
 * screen of numbers measures hundreds of strings: the paint is reused per
 * size and weight, and text that fits on one line takes `BoringLayout`, which
 * skips line breaking entirely.
 */
internal class NativeTextMeasurer(
    private val metrics: DisplayMetrics,
    private val heavier: Int = 0,
) {
    constructor(resources: Resources) : this(resources.displayMetrics, boldText(resources.configuration))

    /** The paint the last measurement used; labels in one list share a style. */
    private var painted: TextPaint? = null
    private var paintedSize = Float.NaN
    private var paintedWeight = 0
    private var paintedFace = SYSTEM_FACE

    /**
     * Returns the logical width and height of UTF-8 [text] at [fontSize] (in the
     * scaled points text views use) in [face], and [rtl] direction within
     * [width] logical points: `-1` is unbounded and `-2` is the widest word.
     * Each line is [lineHeight] scaled points tall, or the font's own height
     * when that is `0`.
     * [face] is a declared face's position in `fonts.json`, drawn at [weight],
     * or `-1` for the system font at CSS [weight].
     */
    @Suppress("unused") // Called by JNI.
    fun measure(
        text: ByteArray,
        fontSize: Float,
        weight: Int,
        face: Int,
        width: Float,
        rtl: Boolean,
        lineHeight: Float,
    ): FloatArray {
        val value = text.toString(Charsets.UTF_8)
        val paint = paint(fontSize, weight, face)
        val limit =
            when (width) {
                UNBOUNDED -> Layout.getDesiredWidth(value, paint)
                WIDEST_WORD -> value.split(Regex("\\s+")).maxOfOrNull { Layout.getDesiredWidth(it, paint) } ?: 0f
                else -> width * metrics.density
            }
        val bound = ceil(limit.toDouble()).toInt().coerceAtLeast(1)
        val direction = if (rtl) TextDirectionHeuristics.RTL else TextDirectionHeuristics.LTR
        // Text without tabs or bidi overrides that fits in the bound lays out
        // as one run, which `BoringLayout` measures without a line breaker.
        // It always lays out exactly one line, so text wider than the bound
        // must wrap through `StaticLayout`, as `TextView` does.
        val boring =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                BoringLayout.isBoring(value, paint, direction, true, null)?.takeIf { it.width <= bound }
            } else {
                null
            }
        val measured =
            if (boring != null) {
                BoringLayout.make(
                    value,
                    paint,
                    bound,
                    Layout.Alignment.ALIGN_NORMAL,
                    1.0f,
                    0.0f,
                    boring,
                    false,
                )
            } else {
                NativeTextLayout.layout(value, paint, bound, direction)
            }

        var widest = 0f
        repeat(measured.lineCount) { widest = max(widest, measured.getLineWidth(it)) }
        val pixels = ceil(widest.coerceAtMost(limit.coerceAtLeast(0f)).toDouble()).toFloat()
        val logicalWidth = pixels / metrics.density
        // Pixel rounding can cross a fractional logical constraint. The
        // renderer snaps the final frame outward to pixels separately.
        val constrainedWidth = if (width >= 0f) logicalWidth.coerceAtMost(width) else logicalWidth

        val height =
            if (lineHeight > 0f) {
                measured.lineCount * NativeTextLayout.lineHeight(lineHeight, fontSize, metrics)
            } else {
                measured.height.toFloat()
            }

        return floatArrayOf(constrainedWidth, height / metrics.density)
    }

    private fun paint(
        size: Float,
        weight: Int,
        face: Int,
    ): TextPaint {
        val existing = painted

        if (existing != null && size == paintedSize && weight == paintedWeight && face == paintedFace) {
            return existing
        }

        val paint =
            (existing ?: TextPaint(TextPaint.ANTI_ALIAS_FLAG)).apply {
                textSize = NativeTextLayout.fontSize(size, metrics)

                val chosen = if (face == SYSTEM_FACE) nativeTypeface(weight) else NativeFonts.face(face, weight)
                typeface = chosen.heavier(heavier)
                isAntiAlias = true
            }
        painted = paint
        paintedSize = size
        paintedWeight = weight
        paintedFace = face

        return paint
    }

    private companion object {
        const val UNBOUNDED = -1f
        const val WIDEST_WORD = -2f
        const val SYSTEM_FACE = -1
    }
}
