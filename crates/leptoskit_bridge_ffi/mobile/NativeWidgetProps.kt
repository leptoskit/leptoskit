package dev.leptoskit.mobile

import android.content.res.ColorStateList
import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.text.InputFilter
import android.text.InputType
import android.text.Spannable
import android.text.SpannableStringBuilder
import android.text.style.BackgroundColorSpan
import android.text.style.ForegroundColorSpan
import android.text.style.StyleSpan
import android.view.Gravity
import android.view.View
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.CompoundButton
import android.widget.EditText
import android.widget.ImageView
import android.widget.ProgressBar
import android.widget.Switch
import android.widget.TextView
import org.json.JSONArray
import org.json.JSONObject
import java.util.WeakHashMap
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.floor
import kotlin.math.ln
import kotlin.math.sin
import kotlin.math.sqrt

internal class NativeWidgetProps(
    private val density: () -> Float,
) {
    /** The backdrop each view last received, so an unchanged one is not drawn again. */
    private val backdrops = WeakHashMap<View, Backdrop>()

    /** The text style each label last received. */
    private val textStyles = WeakHashMap<TextView, TextStyle>()
    private val keyListeners = WeakHashMap<EditText, android.text.method.KeyListener?>()

    /** The padding each field's theme gave it, kept while the app sets its own. */
    private val themePadding = WeakHashMap<TextView, Rect>()

    /**
     * Apply shared visual state before control-specific text and image state.
     *
     * Each property is set only when it changes: a new or reused view
     * already holds most values, and every Android setter invalidates or
     * re-lays out the view, which added up across a screen of views.
     *
     * [keepsText] leaves a text field's words alone, while the guest has yet
     * to answer newer ones than its value.
     */
    fun apply(
        widget: View,
        props: WidgetProps,
        keepsText: Boolean = false,
    ) {
        val description = props.accessibilityLabel

        if (widget.contentDescription?.toString() != description) widget.contentDescription = description
        if (props.direction != null) {
            val dir = if (props.isRtl) View.LAYOUT_DIRECTION_RTL else View.LAYOUT_DIRECTION_LTR
            if (widget.layoutDirection != dir) widget.layoutDirection = dir
        }
        val enabled = props.enabled ?: true

        if (widget.isEnabled != enabled) widget.isEnabled = enabled
        val visibility = if (props.hidden == true) View.INVISIBLE else View.VISIBLE

        if (widget.visibility != visibility) widget.visibility = visibility
        // A control whose app draws its focus indicator gets no default
        // keyboard-focus highlight on top of it.
        val highlight = !drawsOwnFocus(props)

        if (widget.defaultFocusHighlightEnabled != highlight) widget.defaultFocusHighlightEnabled = highlight
        val alpha = (props.opacity ?: 1.0).toFloat()

        // An animated widget's opacity is the renderer's motion to set.
        if (props.animation == null && widget.alpha != alpha) widget.alpha = alpha

        // A label draws its own rounded background, so only its `clip` cuts its ink.
        val rounded = (props.cornerRadius ?: 0.0) > 0 && widget !is NativeLabel && widget !is PressButton
        val clip = props.clip == true || rounded
        backdrop(widget, props, clip)

        if (widget.clipToOutline != clip) widget.clipToOutline = clip

        // A button without paint of its own keeps a platform pressed ripple;
        // painted buttons show their `active:` styles or the shared dim.
        if (widget is PressButton) {
            val painted =
                props.background != null ||
                    props.borderWidth != null ||
                    props.borderWidths?.any == true ||
                    props.cornerRadius != null
            widget.foreground = if (painted) null else widget.ripple
        }

        if (widget is TextView) applyText(widget, props, keepsText)
        applyControl(widget, props)
        applyAria(widget, props)

        if (widget is NativeRiveImage) {
            widget.scaleType = ImageView.ScaleType.FIT_CENTER
            widget.importantForAccessibility =
                if (props.aria?.hidden == true) {
                    View.IMPORTANT_FOR_ACCESSIBILITY_NO
                } else {
                    View.IMPORTANT_FOR_ACCESSIBILITY_YES
                }
        } else if (widget is ImageView) {
            applyImage(widget, props)
        }

        if (widget is NativeVectorView) applyVector(widget, props)
    }

    /** Maps WAI-ARIA roles, states, live regions, and hints to Android accessibility APIs. */
    private fun applyAria(
        widget: View,
        props: WidgetProps,
    ) {
        val aria = props.aria ?: return
        if (aria.hidden != null) {
            widget.importantForAccessibility =
                if (aria.hidden) {
                    View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
                } else {
                    View.IMPORTANT_FOR_ACCESSIBILITY_YES
                }
        }
        when (aria.live) {
            "polite" -> widget.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
            "assertive" -> widget.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_ASSERTIVE
            "off" -> widget.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_NONE
        }
        val valueText = aria.valueText
        if (valueText != null && android.os.Build.VERSION.SDK_INT >= 30) {
            widget.stateDescription = valueText
        }
        val role = aria.role
        val hasSelected = aria.selected != null
        val selected = aria.selected == true
        val checked = aria.checked
        val invalid = aria.invalid
        val desc = aria.description
        val roleDesc = aria.roleDescription
        val posInSet = aria.posInSet
        val setSize = aria.setSize

        if (role != null || hasSelected || checked != null || invalid != null || desc != null || roleDesc != null || posInSet != null) {
            widget.accessibilityDelegate =
                object : View.AccessibilityDelegate() {
                    override fun onInitializeAccessibilityNodeInfo(
                        host: View,
                        info: AccessibilityNodeInfo,
                    ) {
                        super.onInitializeAccessibilityNodeInfo(host, info)
                        if (role == "heading" && android.os.Build.VERSION.SDK_INT >= 28) info.isHeading = true
                        when (role) {
                            "button" -> info.className = Button::class.java.name
                            "checkbox" -> info.className = android.widget.CheckBox::class.java.name
                            "radio" -> info.className = android.widget.RadioButton::class.java.name
                            "switch" -> info.className = Switch::class.java.name
                            "slider" -> info.className = android.widget.SeekBar::class.java.name
                            "progressbar" -> info.className = ProgressBar::class.java.name
                            "textbox", "searchbox" -> info.className = EditText::class.java.name
                        }
                        if (hasSelected) info.isSelected = selected
                        if (checked != null) {
                            info.isCheckable = true
                            info.isChecked = checked == "true"
                        }
                        if (invalid != null && invalid != "false") info.isContentInvalid = true
                        if (desc != null && android.os.Build.VERSION.SDK_INT >= 26) info.hintText = desc
                        if (roleDesc != null) info.extras.putCharSequence("AccessibilityNodeInfo.roleDescription", roleDesc)
                        if (posInSet != null && setSize != null) {
                            info.collectionItemInfo =
                                AccessibilityNodeInfo.CollectionItemInfo.obtain(posInSet - 1, 1, 0, 1, false, selected)
                        }
                    }
                }
        }
    }

    private fun applyControl(
        widget: View,
        props: WidgetProps,
    ) {
        val tint = ColorStateList.valueOf(props.color?.let(NativeWidgetColor::argb) ?: 0xff2563eb.toInt())
        when (widget) {
            is CompoundButton -> {
                widget.isChecked = props.checked ?: false
                val dark =
                    widget.resources.configuration.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK ==
                        android.content.res.Configuration.UI_MODE_NIGHT_YES
                val checkedTint =
                    ColorStateList(
                        arrayOf(intArrayOf(android.R.attr.state_checked), intArrayOf()),
                        intArrayOf(tint.defaultColor, if (dark) 0xffbbbbbb.toInt() else 0xff616161.toInt()),
                    )

                if (widget is Switch) {
                    widget.thumbTintList = checkedTint
                    widget.trackTintList = checkedTint
                } else {
                    widget.buttonTintList = checkedTint
                }
            }

            is NativeSelectSpinner -> {
                widget.applyOptions(props)
            }

            is NativeSlider -> {
                props.slider?.let { slider ->
                    widget.minimum = slider.min
                    widget.maximum = slider.max
                    widget.step = slider.step
                    val value = slider.value
                    widget.progress = (((value - widget.minimum) / (widget.maximum - widget.minimum)) * widget.max).toInt()

                    if (android.os.Build.VERSION.SDK_INT >= 30) widget.stateDescription = value.toString()
                }
                widget.progressTintList = tint
                widget.thumbTintList = tint
            }

            is ProgressBar -> {
                val progress = props.progress
                val determinate = progress?.determinate
                widget.isIndeterminate = determinate == null
                widget.max = 10000

                if (determinate != null) widget.progress = (determinate * widget.max).toInt()
                widget.progressTintList = tint
                widget.indeterminateTintList = tint

                if (props.running == false) widget.visibility = View.INVISIBLE
            }
        }
    }

    /**
     * Gives the view a background only when it draws something or clips to
     * its outline, reusing the drawable it already has: allocating one for
     * every view, transparent or not, was most of creating a screen.
     */
    private fun backdrop(
        widget: View,
        props: WidgetProps,
        clip: Boolean,
    ) {
        val scale = density()
        val widths = props.borderWidths
        val uniformStroke = ((widths?.takeIf { it.isUniform }?.top ?: props.borderWidth ?: 0.0) * scale).toInt()
        val edges =
            widths?.takeUnless { it.isUniform }?.let {
                EdgeStroke(
                    (it.top * scale).toFloat(),
                    (it.right * scale).toFloat(),
                    (it.bottom * scale).toFloat(),
                    (it.left * scale).toFloat(),
                )
            }
        val backdrop =
            Backdrop(
                color = props.background?.let(NativeWidgetColor::argb) ?: android.graphics.Color.TRANSPARENT,
                radius = (props.cornerRadius ?: 0.0).toFloat() * scale,
                strokeWidth = if (edges != null) 0 else uniformStroke,
                strokeColor = props.borderColor?.let(NativeWidgetColor::argb) ?: 0,
                edges = edges,
            )

        if (backdrops[widget] == backdrop) return
        backdrops[widget] = backdrop

        widget.background =
            if (!backdrop.draws && !clip) {
                null
            } else if (edges != null) {
                PerEdgeBorderDrawable(backdrop.color, backdrop.radius, backdrop.strokeColor, edges)
            } else {
                (widget.background as? GradientDrawable ?: GradientDrawable()).apply {
                    setColor(backdrop.color)
                    cornerRadius = backdrop.radius
                    setStroke(backdrop.strokeWidth, backdrop.strokeColor)
                }
            }
    }

    /** Whether the app draws this control's focus indicator: `Element::draws_own_focus`. */
    private fun drawsOwnFocus(props: WidgetProps): Boolean =
        props.rest
            ?.optJSONObject("extra")
            ?.optJSONObject("focus_ring")
            ?.optString("Str") == "drawn"

    private data class EdgeStroke(
        val top: Float,
        val right: Float,
        val bottom: Float,
        val left: Float,
    ) {
        val any get() = top > 0f || right > 0f || bottom > 0f || left > 0f
    }

    /** Draws a background fill plus independent per-edge border strokes. */
    private class PerEdgeBorderDrawable(
        fillColor: Int,
        private val radius: Float,
        strokeColor: Int,
        private val edges: EdgeStroke,
    ) : Drawable() {
        private val fillPaint =
            Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = fillColor
                style = Paint.Style.FILL
            }
        private val edgePaint =
            Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = strokeColor
                style = Paint.Style.FILL
            }
        private val rect = RectF()

        override fun draw(canvas: Canvas) {
            rect.set(bounds)
            if (fillPaint.color != android.graphics.Color.TRANSPARENT) {
                if (radius > 0f) canvas.drawRoundRect(rect, radius, radius, fillPaint) else canvas.drawRect(rect, fillPaint)
            }
            if (edges.top > 0f) canvas.drawRect(rect.left, rect.top, rect.right, rect.top + edges.top, edgePaint)
            if (edges.right > 0f) canvas.drawRect(rect.right - edges.right, rect.top, rect.right, rect.bottom, edgePaint)
            if (edges.bottom > 0f) canvas.drawRect(rect.left, rect.bottom - edges.bottom, rect.right, rect.bottom, edgePaint)
            if (edges.left > 0f) canvas.drawRect(rect.left, rect.top, rect.left + edges.left, rect.bottom, edgePaint)
        }

        override fun setAlpha(alpha: Int) {
            fillPaint.alpha = alpha
            edgePaint.alpha = alpha
        }

        override fun setColorFilter(colorFilter: ColorFilter?) {
            fillPaint.colorFilter = colorFilter
            edgePaint.colorFilter = colorFilter
        }

        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** A view's background color, corner radius and border. */
    private data class Backdrop(
        val color: Int,
        val radius: Float,
        val strokeWidth: Int,
        val strokeColor: Int,
        val edges: EdgeStroke? = null,
    ) {
        val draws
            get() =
                color != android.graphics.Color.TRANSPARENT ||
                    radius > 0 ||
                    strokeWidth > 0 ||
                    edges?.any == true
    }

    /** A label's size, color, weight and alignment. */
    private data class TextStyle(
        val size: Float,
        val color: Int,
        /** The CSS weight, from 100 to 900. */
        val weight: Int,
        /** The declared family, or null for the system font. */
        val family: Int?,
        val italic: Boolean,
        /** Every line's height in pixels, or null for the font's own. */
        val lineHeight: Float?,
        val gravity: Int,
        val spans: List<TextSpan>? = null,
    )

    /** A labelled drawing is an image to accessibility services; an unlabelled one is decorative. */
    private fun applyVector(
        widget: NativeVectorView,
        props: WidgetProps,
    ) {
        widget.importantForAccessibility =
            if (props.accessibilityLabel.isNullOrEmpty()) {
                View.IMPORTANT_FOR_ACCESSIBILITY_NO
            } else {
                View.IMPORTANT_FOR_ACCESSIBILITY_YES
            }

        val rest = props.rest
        widget.drawing =
            if (rest == null || rest.isNull("drawing")) null else NativeVectorDrawing.decode(rest.getJSONObject("drawing"))
    }

    /**
     * Keeps a label's or a field's text inside the app's padding: layout gives
     * the view its border box, so the view leaves the space itself. A field
     * without any keeps its theme's.
     */
    private fun applyInsets(
        widget: TextView,
        insets: ContentInsets?,
    ) {
        val current = Rect(widget.paddingLeft, widget.paddingTop, widget.paddingRight, widget.paddingBottom)
        val padding =
            if (insets != null) {
                if (widget is EditText && widget !in themePadding) themePadding[widget] = current
                val scale = density()
                // Rounded down, so the text keeps every pixel it was measured for.
                Rect(
                    (insets.left * scale).toInt(),
                    (insets.top * scale).toInt(),
                    (insets.right * scale).toInt(),
                    (insets.bottom * scale).toInt(),
                )
            } else if (widget is NativeLabel) {
                Rect()
            } else {
                themePadding.remove(widget) ?: return
            }

        if (current != padding) widget.setPadding(padding.left, padding.top, padding.right, padding.bottom)
    }

    private fun applyText(
        widget: TextView,
        props: WidgetProps,
        keepsText: Boolean,
    ) {
        val value = if (keepsText) widget.text.toString() else textValue(widget, props)
        val fontSize = (props.fontSize ?: DEFAULT_FONT_SIZE).toFloat()
        // Text fields keep their own single-line height.
        val lineHeight =
            if (widget is EditText) {
                null
            } else {
                props.lineHeight?.let { NativeTextLayout.lineHeight(it.toFloat(), fontSize, widget.resources.displayMetrics) }
            }
        val spans = if (widget is EditText) null else props.spans?.takeIf { it.isNotEmpty() }
        val retext =
            widget.text.toString() != value ||
                textStyles[widget]?.lineHeight != lineHeight ||
                textStyles[widget]?.spans != spans

        if (retext) {
            val cursor = if (widget is EditText && widget.isFocused) TextCursor.of(widget) else null
            widget.text =
                if (spans != null) {
                    buildSpans(spans, lineHeight)
                } else {
                    ExactLineHeightSpan.lined(value, lineHeight)
                }
            cursor?.restore(widget as EditText)
        }
        NativeTextLayout.apply(widget)
        applyInsets(widget, props.contentInsets)
        val hint = props.placeholder

        if (widget.hint?.toString() != hint) widget.hint = hint

        if (widget is EditText) applyAutofill(widget, props)

        // Keyboard shape, capitalization, correction and the return-key name.
        if (widget is EditText) {
            val secure = widget.inputType and InputType.TYPE_MASK_VARIATION == InputType.TYPE_TEXT_VARIATION_PASSWORD
            if (!secure) {
                val keyboard = props.keyboard ?: "text"
                val capitalize = props.capitalize ?: "none"
                val autocorrect = props.autocorrect ?: true
                var inputType =
                    when (keyboard) {
                        "email" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
                        "phone" -> InputType.TYPE_CLASS_PHONE
                        "url" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
                        "number" -> InputType.TYPE_CLASS_NUMBER
                        "decimal" -> InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_DECIMAL
                        else -> InputType.TYPE_CLASS_TEXT
                    }
                if (inputType and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_TEXT) {
                    inputType = inputType or
                        when (capitalize) {
                            "words" -> InputType.TYPE_TEXT_FLAG_CAP_WORDS
                            "sentences" -> InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                            "characters" -> InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS
                            else -> 0
                        }
                }
                if (!autocorrect) inputType = inputType or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                if (widget is NativeTextArea && inputType and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_TEXT) {
                    inputType = inputType or InputType.TYPE_TEXT_FLAG_MULTI_LINE
                }
                if (widget.inputType != inputType) widget.inputType = inputType
            }

            // A read-only field refuses edits but stays selectable.
            val readOnly = props.readOnly == true
            if (readOnly) {
                if (keyListeners[widget] == null) keyListeners[widget] = widget.keyListener
                widget.keyListener = null
            } else if (widget.keyListener == null) {
                widget.keyListener = keyListeners[widget]
            }

            // The longest value the field accepts.
            val maxLength = props.maxLength
            if (maxLength == null) {
                widget.filters = emptyArray()
            } else if (widget.filters
                    ?.filterIsInstance<InputFilter.LengthFilter>()
                    ?.firstOrNull()
                    ?.max != maxLength
            ) {
                widget.filters = arrayOf(InputFilter.LengthFilter(maxLength))
            }

            // What the return key is named. A text area's return key adds a
            // line, so it names no action.
            val ime =
                if (widget is NativeTextArea) {
                    EditorInfo.IME_FLAG_NO_ENTER_ACTION
                } else {
                    when (props.submitLabel ?: "done") {
                        "go" -> EditorInfo.IME_ACTION_GO
                        "next" -> EditorInfo.IME_ACTION_NEXT
                        "search" -> EditorInfo.IME_ACTION_SEARCH
                        "send" -> EditorInfo.IME_ACTION_SEND
                        else -> EditorInfo.IME_ACTION_DONE
                    }
                }
            if (widget.imeOptions != ime) widget.imeOptions = ime
        }

        val weight = cssWeight(props.fontWeight)
        // A button centres its label unless the element aligns it, as web
        // buttons and UIKit buttons do.
        // A text area starts its text at the top, like a `<textarea>`.
        val vertical = if (widget is NativeTextArea) Gravity.TOP else Gravity.CENTER_VERTICAL
        val unaligned = if (widget is Button) Gravity.CENTER else Gravity.START or vertical
        val style =
            TextStyle(
                size = fontSize,
                color = props.color?.let(NativeWidgetColor::argb) ?: android.graphics.Color.BLACK,
                weight = weight,
                family = props.fontFamily,
                italic = props.italic,
                lineHeight = lineHeight,
                gravity =
                    when (props.textAlign) {
                        "center" -> Gravity.CENTER
                        "end" -> Gravity.END or vertical
                        "start" -> Gravity.START or vertical
                        else -> unaligned
                    },
                spans = spans,
            )

        if (textStyles[widget] == style) return
        textStyles[widget] = style
        widget.textSize = style.size
        widget.setTextColor(style.color)
        widget.typeface = NativeFonts.typeface(style.family, style.weight, style.italic)
        widget.gravity = style.gravity
    }

    private fun buildSpans(
        spans: List<TextSpan>,
        lineHeight: Float?,
    ): CharSequence {
        val builder = SpannableStringBuilder()
        for (span in spans) {
            val start = builder.length
            builder.append(span.text)
            val end = builder.length
            span.color?.let {
                builder.setSpan(ForegroundColorSpan(NativeWidgetColor.argb(it)), start, end, Spannable.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
            span.background?.let {
                builder.setSpan(BackgroundColorSpan(NativeWidgetColor.argb(it)), start, end, Spannable.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
            val bold = span.fontWeight?.let { cssWeight(it) >= 600 } == true
            val italic = span.italic == true
            val styleFlag =
                when {
                    bold && italic -> Typeface.BOLD_ITALIC
                    bold -> Typeface.BOLD
                    italic -> Typeface.ITALIC
                    else -> null
                }
            if (styleFlag != null) {
                builder.setSpan(StyleSpan(styleFlag), start, end, Spannable.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
        }
        if (lineHeight != null && builder.isNotEmpty()) {
            builder.setSpan(ExactLineHeightSpan(lineHeight), 0, builder.length, Spannable.SPAN_INCLUSIVE_INCLUSIVE)
        }
        return builder
    }

    /**
     * Tells autofill services what a field holds, from its `autocomplete`
     * hint. A password field without one holds the person's password.
     */
    private fun applyAutofill(
        widget: EditText,
        props: WidgetProps,
    ) {
        val secure = widget.inputType and InputType.TYPE_MASK_VARIATION == InputType.TYPE_TEXT_VARIATION_PASSWORD
        val hint =
            props.autocomplete
                ?.lowercase()
                ?.split(Regex("\\s+"))
                ?.firstNotNullOfOrNull(::autofillHint)
                ?: View.AUTOFILL_HINT_PASSWORD.takeIf { secure }
        // Android appends hints of its own, such as `passwordAuto` on a
        // password field, so only the leading hint is ours to compare.
        if (widget.autofillHints?.firstOrNull() != hint) widget.setAutofillHints(*listOfNotNull(hint).toTypedArray())
    }

    /** The autofill hint for an HTML `autocomplete` token password managers read. */
    private fun autofillHint(token: String): String? =
        when (token) {
            "username" -> View.AUTOFILL_HINT_USERNAME

            "email" -> View.AUTOFILL_HINT_EMAIL_ADDRESS

            "current-password" -> View.AUTOFILL_HINT_PASSWORD

            // AndroidX's `HintConstants.AUTOFILL_HINT_NEW_PASSWORD`.
            "new-password" -> "newPassword"

            else -> null
        }

    private fun applyImage(
        widget: ImageView,
        props: WidgetProps,
    ) {
        val source = props.source

        if (source == null) {
            widget.setImageDrawable(null)
        } else if (BundledAsset.isAsset(source)) {
            widget.setImageBitmap(BundledAsset.bitmap(widget.context, source))
        } else {
            val uri = android.net.Uri.parse(source)
            require(uri.scheme == "file") { "Image requires a readable file URL: $source" }
            widget.setImageURI(uri)
            check(widget.drawable != null) { "Cannot load image: $source" }
        }
    }

    private fun textValue(
        widget: TextView,
        props: WidgetProps,
    ): String {
        if (widget is EditText) return props.value ?: props.text ?: ""
        return props.text ?: ""
    }

    private companion object {
        const val DEFAULT_FONT_SIZE = 14.0
    }
}

/**
 * Where a person was typing when the app replaced the text. Android moves the
 * cursor to the start of new text, so the next letter would go in front.
 */
internal class TextCursor private constructor(
    private val offset: Int,
    private val after: String,
) {
    /** Before the same text as it was, or as far along as the new text reaches. */
    fun restore(field: EditText) {
        val text = field.text
        field.setSelection(if (text.endsWith(after)) text.length - after.length else minOf(offset, text.length))
    }

    companion object {
        /** Null for a field without a cursor. */
        fun of(field: EditText): TextCursor? {
            val offset = field.selectionEnd
            return if (offset < 0) null else TextCursor(offset, field.text.substring(offset))
        }
    }
}

/** Native render colors use RGBA bytes; Android controls consume ARGB integers. */
internal object NativeWidgetColor {
    private const val ALPHA_SHIFT = 24
    private const val RGB_SHIFT = 8
    private const val COMPONENT_MASK = 255L

    fun argb(rgba: Long): Int = ((rgba ushr RGB_SHIFT) or ((rgba and COMPONENT_MASK) shl ALPHA_SHIFT)).toInt()
}

/**
 * A `Vector`'s `drawing` prop: outlines in view-box coordinates, mapped onto the frame at draw time.
 *
 * Path data arrives canonical (absolute `M`, `L`, `Q`, `C` and `Z`, one space between tokens), so it
 * splits on spaces instead of parsing SVG. Every field but the view box is optional and decodes to its
 * default; malformed data, an unknown keyword, or an invalid number fails the render batch. Drawings
 * compare by value, so an unchanged drawing sent again is not remapped.
 */
internal data class NativeVectorDrawing(
    val viewBox: RectF,
    val scaling: Scaling,
    /** The share of the spare width placed left of a fitted or filled drawing. */
    val alignX: Float,
    /** The share of the spare height placed above a fitted or filled drawing. */
    val alignY: Float,
    val paths: List<NativeVectorPath>,
) {
    /** How the view box maps onto the frame. */
    enum class Scaling {
        /** Uniform and as large as fits, so the whole view box shows: SVG's `meet`. */
        FIT,

        /** Uniform and as small as covers the frame, overflowing it: SVG's `slice`. */
        FILL,

        /** Each axis on its own, filling the frame exactly; alignment does not apply. */
        STRETCH,
    }

    /** Maps view-box coordinates onto a [width] by [height] frame whose origin is its top-left corner. */
    fun matrix(
        width: Float,
        height: Float,
    ): Matrix {
        val frameWidth = width.coerceAtLeast(0f)
        val frameHeight = height.coerceAtLeast(0f)
        val scaleX = frameWidth / viewBox.width()
        val scaleY = frameHeight / viewBox.height()
        val matrix = Matrix()

        if (scaling == Scaling.STRETCH) {
            matrix.setScale(scaleX, scaleY)
            matrix.postTranslate(-viewBox.left * scaleX, -viewBox.top * scaleY)
        } else {
            val scale = if (scaling == Scaling.FIT) minOf(scaleX, scaleY) else maxOf(scaleX, scaleY)
            matrix.setScale(scale, scale)
            matrix.postTranslate(
                (frameWidth - viewBox.width() * scale) * alignX - viewBox.left * scale,
                (frameHeight - viewBox.height() * scale) * alignY - viewBox.top * scale,
            )
        }

        return matrix
    }

    companion object {
        private const val CENTER = 0.5f

        fun decode(drawing: JSONObject): NativeVectorDrawing {
            val box = drawing.getJSONObject("view_box")
            val minX = box.getDouble("min_x").toFloat()
            val minY = box.getDouble("min_y").toFloat()
            val width = box.getDouble("width").toFloat()
            val height = box.getDouble("height").toFloat()
            require(listOf(minX, minY, width, height).all { it.isFinite() } && width > 0f && height > 0f) {
                "A view box needs a positive, finite size: $box"
            }

            val scaling =
                when (val scaling = drawing.optString("scaling", "fit")) {
                    "fit" -> Scaling.FIT
                    "fill" -> Scaling.FILL
                    "stretch" -> Scaling.STRETCH
                    else -> throw IllegalArgumentException("Unknown vector scaling: $scaling")
                }
            val align = if (drawing.isNull("align")) null else drawing.getJSONObject("align")
            val paths = drawing.optJSONArray("paths") ?: JSONArray()

            return NativeVectorDrawing(
                RectF(minX, minY, minX + width, minY + height),
                scaling,
                align?.let { align(it.getString("x")) } ?: CENTER,
                align?.let { align(it.getString("y")) } ?: CENTER,
                List(paths.length()) { NativeVectorPath.decode(paths.getJSONObject(it)) },
            )
        }

        /** The share of the spare space placed before the drawing for an alignment keyword. */
        private fun align(keyword: String): Float =
            when (keyword) {
                "start" -> 0f
                "center" -> CENTER
                "end" -> 1f
                else -> throw IllegalArgumentException("Unknown vector alignment: $keyword")
            }
    }
}

/** One outline painted with an optional fill, then an optional stroke. */
internal data class NativeVectorPath(
    /** The canonical path data. */
    val data: String,
    val fill: Int?,
    /** Which regions of a self-intersecting or nested outline the fill covers. */
    val fillType: Path.FillType,
    val stroke: NativeVectorStroke?,
) {
    /** The outline in view-box coordinates; malformed data fails construction. */
    val outline: Path = parse(data)

    companion object {
        fun decode(path: JSONObject): NativeVectorPath =
            NativeVectorPath(
                path.getString("data"),
                if (path.isNull("fill")) null else NativeWidgetColor.argb(path.getLong("fill")),
                when (val rule = path.optString("fill_rule", "nonzero")) {
                    "nonzero" -> Path.FillType.WINDING
                    "evenodd" -> Path.FillType.EVEN_ODD
                    else -> throw IllegalArgumentException("Unknown fill rule: $rule")
                },
                if (path.isNull("stroke")) null else NativeVectorStroke.decode(path.getJSONObject("stroke")),
            )

        /** Builds canonical path data in view-box coordinates. */
        fun parse(data: String): Path {
            val path = Path()
            val tokens = data.split(' ').filter { it.isNotEmpty() }
            var index = 0

            fun number(): Float {
                val value = tokens.getOrNull(index++)?.toFloatOrNull()
                require(value != null && value.isFinite()) { "Invalid vector path data: $data" }

                return value
            }

            while (index < tokens.size) {
                val command = tokens[index++]
                require(command == "M" || index > 1) { "Vector path data must start with M: $data" }

                when (command) {
                    "M" -> path.moveTo(number(), number())
                    "L" -> path.lineTo(number(), number())
                    "Q" -> path.quadTo(number(), number(), number(), number())
                    "C" -> path.cubicTo(number(), number(), number(), number(), number(), number())
                    "Z" -> path.close()
                    else -> throw IllegalArgumentException("Unsupported vector path command $command: $data")
                }
            }

            return path
        }
    }
}

/** How an outline is stroked: in layout units when fixed, in view-box units when it scales with the drawing. */
internal data class NativeVectorStroke(
    val color: Int,
    val width: Float,
    val cap: Paint.Cap,
    val join: Paint.Join,
    /** The ratio of miter length to line width beyond which a miter join is beveled. */
    val miterLimit: Float,
    /** Alternating dash and gap lengths: empty for a solid line, else an even count. */
    val dashes: List<Float>,
    /** How far into the dash pattern the stroke starts. */
    val dashOffset: Float,
    /** Whether the width and dashes follow the drawing's scale instead of staying in layout units. */
    val scalesWithDrawing: Boolean,
) {
    companion object {
        /** SVG's default miter limit: strokes miter until the miter length reaches four line widths. */
        const val MITER_LIMIT = 4f

        fun decode(stroke: JSONObject): NativeVectorStroke {
            val width = stroke.getDouble("width").toFloat()
            require(width.isFinite() && width > 0f) { "A stroke width must be finite and positive: $width" }

            val miterLimit = stroke.optDouble("miter_limit", MITER_LIMIT.toDouble()).toFloat()
            require(miterLimit.isFinite() && miterLimit >= 1f) { "A miter limit must be finite and at least 1: $stroke" }

            val lengths = if (stroke.isNull("dashes")) JSONArray() else stroke.getJSONArray("dashes")
            val dashes = List(lengths.length()) { lengths.getDouble(it).toFloat() }
            val dashOffset = stroke.optDouble("dash_offset", 0.0).toFloat()
            require(dashOffset.isFinite() && dashes.all { it.isFinite() && it >= 0f }) {
                "Dash lengths must be finite and non-negative, and the dash offset finite: $stroke"
            }

            // As the core's `Stroke::dashes`: an all-zero list is solid, and an odd one repeats to make it even.
            val pattern =
                when {
                    dashes.all { it == 0f } -> emptyList()
                    dashes.size % 2 == 0 -> dashes
                    else -> dashes + dashes
                }

            return NativeVectorStroke(
                NativeWidgetColor.argb(stroke.getLong("color")),
                width,
                when (val cap = stroke.optString("cap", "butt")) {
                    "butt" -> Paint.Cap.BUTT
                    "round" -> Paint.Cap.ROUND
                    "square" -> Paint.Cap.SQUARE
                    else -> throw IllegalArgumentException("Unknown stroke cap: $cap")
                },
                when (val join = stroke.optString("join", "miter")) {
                    "miter" -> Paint.Join.MITER
                    "round" -> Paint.Join.ROUND
                    "bevel" -> Paint.Join.BEVEL
                    else -> throw IllegalArgumentException("Unknown stroke join: $join")
                },
                miterLimit,
                pattern,
                if (pattern.isEmpty()) 0f else dashOffset,
                when (val scaling = stroke.optString("scaling", "fixed")) {
                    "fixed" -> false
                    "drawing" -> true
                    else -> throw IllegalArgumentException("Unknown stroke scaling: $scaling")
                },
            )
        }
    }
}

/** A translation along one axis: layout units plus a percentage of the widget's own size. */
internal data class MotionOffset(
    val points: Float = 0f,
    val percent: Float = 0f,
) {
    /** In pixels, for a widget [size] pixels long. */
    fun resolve(
        size: Float,
        density: Float,
    ) = points * density + percent / 100f * size

    fun lerp(
        to: MotionOffset,
        t: Float,
    ) = MotionOffset(mix(points, to.points, t), mix(percent, to.percent, t))

    companion object {
        val ZERO = MotionOffset()

        fun fromJson(offset: JSONObject?) =
            offset?.let { MotionOffset(it.optDouble("points", 0.0).toFloat(), it.optDouble("percent", 0.0).toFloat()) } ?: ZERO
    }
}

/** Moves, scales, and rotates a widget's drawing about its center, as `leptoskit_animation::Transform`. */
internal data class MotionTransform(
    val translateX: MotionOffset = MotionOffset.ZERO,
    val translateY: MotionOffset = MotionOffset.ZERO,
    val scaleX: Float = 1f,
    val scaleY: Float = 1f,
    /** Clockwise degrees. */
    val rotate: Float = 0f,
) {
    /** Which of [TRANSLATE], [SCALE], and [ROTATE] differ from no transform. */
    val parts: Int
        get() =

            (if (translateX != MotionOffset.ZERO || translateY != MotionOffset.ZERO) TRANSLATE else 0) or

                (if (scaleX != 1f || scaleY != 1f) SCALE else 0) or

                (if (rotate != 0f) ROTATE else 0)

    fun lerp(
        to: MotionTransform,
        t: Float,
    ) = MotionTransform(
        translateX.lerp(to.translateX, t),
        translateY.lerp(to.translateY, t),
        mix(scaleX, to.scaleX, t),
        mix(scaleY, to.scaleY, t),
        mix(rotate, to.rotate, t),
    )

    /** This transform with [other]'s values for [parts]. */
    fun withParts(
        other: MotionTransform,
        parts: Int,
    ) = MotionTransform(
        if (parts and TRANSLATE != 0) other.translateX else translateX,
        if (parts and TRANSLATE != 0) other.translateY else translateY,
        if (parts and SCALE != 0) other.scaleX else scaleX,
        if (parts and SCALE != 0) other.scaleY else scaleY,
        if (parts and ROTATE != 0) other.rotate else rotate,
    )

    companion object {
        const val TRANSLATE = 1
        const val SCALE = 2
        const val ROTATE = 4
        val IDENTITY = MotionTransform()

        fun fromJson(transform: JSONObject) =
            MotionTransform(
                MotionOffset.fromJson(transform.optJSONObject("translate_x")),
                MotionOffset.fromJson(transform.optJSONObject("translate_y")),
                transform.optDouble("scale_x", 1.0).toFloat(),
                transform.optDouble("scale_y", 1.0).toFloat(),
                transform.optDouble("rotate", 0.0).toFloat(),
            )
    }
}

/** An opacity and a transform, either unset. */
internal data class MotionVisual(
    val opacity: Float? = null,
    val transform: MotionTransform? = null,
) {
    /** [own] with this visual's set values over it; a transform replaces only the parts it moves. */
    fun over(own: MotionVisual): MotionVisual {
        val base = own.transform ?: MotionTransform.IDENTITY

        return MotionVisual(
            opacity ?: own.opacity,
            transform?.let { base.withParts(it, it.parts) } ?: own.transform,
        )
    }

    companion object {
        fun fromJson(visual: JSONObject) =
            MotionVisual(
                if (visual.isNull("opacity")) null else visual.getDouble("opacity").toFloat(),
                visual.optJSONObject("transform")?.let(MotionTransform::fromJson),
            )
    }
}

/** A cubic Bézier timing curve; linear is `(0, 0, 1, 1)`. */
internal data class MotionEasing(
    val x1: Float,
    val y1: Float,
    val x2: Float,
    val y2: Float,
) {
    /** Eased progress for linear progress [t], as CSS `cubic-bezier()`. */
    fun sample(t: Float): Float {
        if (this == LINEAR || t <= 0f || t >= 1f) return t.coerceIn(0f, 1f)

        fun bezier(
            a: Float,
            b: Float,
            s: Float,
        ) = 3 * a * s * (1 - s) * (1 - s) + 3 * b * s * s * (1 - s) + s * s * s
        var low = 0f
        var high = 1f
        var s = t

        repeat(SOLVE_STEPS) {
            val x = bezier(x1, x2, s)

            if (x < t) low = s else high = s
            s = (low + high) / 2
        }

        return bezier(y1, y2, s)
    }

    companion object {
        private const val SOLVE_STEPS = 24
        val LINEAR = MotionEasing(0f, 0f, 1f, 1f)

        fun fromJson(easing: Any?): MotionEasing {
            val points = (easing as? JSONObject)?.optJSONArray("cubic_bezier") ?: return LINEAR

            return MotionEasing(
                points.getDouble(0).toFloat(),
                points.getDouble(1).toFloat(),
                points.getDouble(2).toFloat(),
                points.getDouble(3).toFloat(),
            )
        }
    }
}

/** How a value moves: for a fixed time along an easing, or on a damped spring until it settles. */
internal sealed interface MotionCurve {
    /** How long it runs, in milliseconds. */
    val durationMs: Float

    /** Progress, possibly past one for a bouncing spring, after [fraction] of [durationMs]. */
    fun progress(fraction: Float): Float

    data class Timing(
        override val durationMs: Float,
        val easing: MotionEasing,
    ) : MotionCurve {
        override fun progress(fraction: Float) = easing.sample(fraction)
    }

    /** The analytic spring `leptoskit_animation::Spring` describes. */
    data class Spring(
        val mass: Float,
        val stiffness: Float,
        val damping: Float,
    ) : MotionCurve {
        private val natural get() = sqrt(stiffness / mass)
        private val ratio get() = damping / (2 * sqrt(stiffness * mass))

        /** How long the spring takes to come within a thousandth of its target and stay there. */
        override val durationMs: Float by lazy(::settleMs)

        override fun progress(fraction: Float) = 1 - displacement(fraction.coerceAtLeast(0f) * durationMs / 1000f)

        private fun settleMs(): Float {
            val ratio = ratio

            if (ratio < 1f) {
                val damped = natural * sqrt(1 - ratio * ratio)
                val amplitude = sqrt(1 + (ratio * natural / damped).let { it * it })
                val decay = ratio * natural

                if (decay <= 0f) return LIMIT_MS

                return (ln(amplitude / THRESHOLD) / decay * 1000f).coerceIn(0f, LIMIT_MS)
            }

            var low = 0f
            var high = LIMIT_MS / 1000f

            if (displacement(high) > THRESHOLD) return LIMIT_MS

            repeat(SETTLE_STEPS) {
                val middle = (low + high) / 2

                if (displacement(middle) > THRESHOLD) low = middle else high = middle
            }

            return high * 1000f
        }

        /** How far from the target the spring is after [t] seconds, released from one at rest. */
        private fun displacement(t: Float): Float {
            val natural = natural
            val ratio = ratio

            return when {
                ratio < 1f -> {
                    val damped = natural * sqrt(1 - ratio * ratio)
                    exp(-ratio * natural * t) * (cos(damped * t) + ratio * natural / damped * sin(damped * t))
                }

                ratio - 1f < CRITICAL -> {
                    exp(-natural * t) * (1 + natural * t)
                }

                else -> {
                    val root = sqrt(ratio * ratio - 1)
                    val fast = -natural * (ratio + root)
                    val slow = -natural * (ratio - root)
                    (slow * exp(fast * t) - fast * exp(slow * t)) / (slow - fast)
                }
            }
        }

        private companion object {
            const val THRESHOLD = 0.001f
            const val LIMIT_MS = 60_000f
            const val CRITICAL = 1.0e-4f
            const val SETTLE_STEPS = 48
        }
    }

    companion object {
        fun fromJson(curve: JSONObject): MotionCurve {
            curve.optJSONObject("spring")?.let {
                return Spring(it.getDouble("mass").toFloat(), it.getDouble("stiffness").toFloat(), it.getDouble("damping").toFloat())
            }
            val timing = curve.getJSONObject("timing")

            return Timing(timing.getDouble("duration_ms").toFloat(), MotionEasing.fromJson(timing.opt("easing")))
        }
    }
}

/** Animates changes to the [properties] bitmask: [OPACITY], [TRANSFORM], [COLORS]. */
internal data class MotionTransition(
    val properties: Int,
    val curve: MotionCurve,
    val delayMs: Float,
) {
    companion object {
        const val OPACITY = 1
        const val TRANSFORM = 2
        const val COLORS = 4

        fun fromJson(transition: JSONObject) =
            MotionTransition(
                transition.getInt("properties"),
                MotionCurve.fromJson(transition.getJSONObject("curve")),
                transition.optDouble("delay_ms", 0.0).toFloat(),
            )
    }
}

internal data class MotionKeyframe(
    val offset: Float,
    val visual: MotionVisual,
    val easing: MotionEasing?,
)

/** A keyframe sequence, sampled as `leptoskit_animation::Keyframes::sample` does. */
internal data class MotionKeyframes(
    val frames: List<MotionKeyframe>,
    val durationMs: Float,
    val delayMs: Float,
    /** How many passes; infinite plays forever. */
    val iterations: Float,
    val alternate: Boolean,
    val easing: MotionEasing,
) {
    /** The transform parts any keyframe moves. */
    val animatedParts get() = frames.fold(0) { parts, frame -> parts or (frame.visual.transform?.parts ?: 0) }

    val animatesOpacity get() = frames.any { it.visual.opacity != null }

    /** The look [elapsedMs] after the sequence started over the widget's [own] look, or null once it ends. */
    fun sample(
        elapsedMs: Float,
        own: MotionVisual,
    ): MotionVisual? {
        val elapsed = elapsedMs - delayMs

        if (elapsed < 0f || durationMs <= 0f) return own
        val passes = elapsed / durationMs

        if (passes >= iterations) return null
        val pass = floor(passes)
        var progress = passes - pass

        if (alternate && pass.toLong() % 2 == 1L) progress = 1 - progress

        val base = own.transform ?: MotionTransform.IDENTITY
        val parts = animatedParts
        val transform =
            if (parts == 0) {
                own.transform
            } else {
                base.withParts(track(progress, base, { it.transform }, MotionTransform::lerp), parts)
            }

        return MotionVisual(track(progress, own.opacity ?: 1f, { it.opacity }, ::mix), transform)
    }

    private fun <T> track(
        progress: Float,
        own: T,
        read: (MotionVisual) -> T?,
        mix: (T, T, Float) -> T,
    ): T {
        var previousOffset = 0f
        var previousValue = own
        var previousEasing = easing

        for (frame in frames) {
            val value = read(frame.visual) ?: continue

            if (frame.offset >= progress) {
                val span = frame.offset - previousOffset

                if (span <= 0f) return value

                return mix(previousValue, value, previousEasing.sample((progress - previousOffset) / span))
            }

            previousOffset = frame.offset
            previousValue = value
            previousEasing = frame.easing ?: easing
        }

        val span = 1 - previousOffset

        if (span <= 0f) return previousValue

        return mix(previousValue, own, previousEasing.sample((progress - previousOffset) / span))
    }

    companion object {
        fun fromJson(keyframes: JSONObject): MotionKeyframes {
            val frames = keyframes.getJSONArray("frames")
            val iterations = keyframes.get("iterations")

            return MotionKeyframes(
                List(frames.length()) { index ->
                    val frame = frames.getJSONObject(index)
                    MotionKeyframe(
                        frame.getDouble("offset").toFloat(),
                        MotionVisual.fromJson(frame),
                        if (frame.isNull("easing")) null else MotionEasing.fromJson(frame.get("easing")),
                    )
                },
                keyframes.getDouble("duration_ms").toFloat(),
                keyframes.optDouble("delay_ms", 0.0).toFloat(),
                (iterations as? JSONObject)?.getDouble("count")?.toFloat() ?: Float.POSITIVE_INFINITY,
                keyframes.optBoolean("alternate"),
                MotionEasing.fromJson(keyframes.opt("easing")),
            )
        }
    }
}

/** How a widget enters from, or exits to, [visual]. */
internal data class MotionPresence(
    val visual: MotionVisual,
    val curve: MotionCurve,
    val delayMs: Float,
) {
    companion object {
        fun fromJson(presence: JSONObject) =
            MotionPresence(
                MotionVisual.fromJson(presence.getJSONObject("visual")),
                MotionCurve.fromJson(presence.getJSONObject("curve")),
                presence.optDouble("delay_ms", 0.0).toFloat(),
            )
    }
}

/** Everything that animates one widget, as `leptoskit_animation::Animation`. */
internal data class MotionAnimation(
    val transition: MotionTransition? = null,
    val keyframes: MotionKeyframes? = null,
    val entering: MotionPresence? = null,
    val exiting: MotionPresence? = null,
    val layout: MotionCurve? = null,
) {
    companion object {
        fun fromJson(animation: JSONObject) =
            MotionAnimation(
                animation.optJSONObject("transition")?.let(MotionTransition::fromJson),
                animation.optJSONObject("keyframes")?.let(MotionKeyframes::fromJson),
                animation.optJSONObject("entering")?.let(MotionPresence::fromJson),
                animation.optJSONObject("exiting")?.let(MotionPresence::fromJson),
                animation.optJSONObject("layout")?.let(MotionCurve::fromJson),
            )
    }
}

internal fun mix(
    from: Float,
    to: Float,
    t: Float,
) = from + (to - from) * t

/**
 * `asset://<path>`: a file in the app's `assets/` folder, which `leptoskit build` packs under the
 * APK's `assets/`. Android decodes PNG, JPEG, and WebP.
 */
internal object BundledAsset {
    private const val SCHEME = "asset://"

    fun isAsset(source: String): Boolean = source.startsWith(SCHEME)

    /** The asset's path inside the APK, or an error when it would leave the assets folder. */
    fun path(source: String): String {
        val path = source.removePrefix(SCHEME)
        require(
            path.isNotEmpty() && '\\' !in path && '\u0000' !in path &&
                path.split('/').none { it.isEmpty() || it == "." || it == ".." },
        ) { "$source is not an asset path inside the app's assets folder" }

        return "assets/$path"
    }

    /**
     * The decoded picture. A debuggable build stops on a missing asset; a release build logs it
     * and shows nothing.
     */
    fun bitmap(
        context: android.content.Context,
        source: String,
    ): android.graphics.Bitmap? {
        val path = path(source)
        val bitmap =
            try {
                context.assets.open(path).use(android.graphics.BitmapFactory::decodeStream)
            } catch (_: java.io.IOException) {
                null
            }

        if (bitmap == null) {
            val message = "Image $source is not in the app, or is not a PNG, JPEG, or WebP (looked for $path in the APK's assets)"
            val debuggable = context.applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0
            check(!debuggable) { message }
            NativeLog.error(NativeLog.RENDER, message)
        }

        return bitmap
    }
}
