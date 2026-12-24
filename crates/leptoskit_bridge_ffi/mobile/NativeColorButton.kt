package dev.leptoskit.mobile

import android.app.AlertDialog
import android.content.Context
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.LayerDrawable
import android.graphics.drawable.RippleDrawable
import android.os.Build
import android.text.InputFilter
import android.text.InputType
import android.view.Gravity
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.GridLayout
import android.widget.LinearLayout
import android.widget.ScrollView

/**
 * A `ColorPicker`: a button in the app's color. Android has no dialog to pick a color in, so a press opens one
 * with a palette and a field for any other `#rrggbb`. It needs no words but Android's own and the app's label.
 */
internal class NativeColorButton(
    context: Context,
    private val picked: (String) -> Unit,
) : Button(context) {
    /** The app's color, as `#rrggbb`. */
    var value = BLACK
        private set

    /** Marks the title of the palette with the app's language, for TalkBack. */
    var spoken: (CharSequence?) -> CharSequence? = { it }

    /** The palette, while it is open. */
    var dialog: AlertDialog? = null
        private set

    init {
        setPadding(0, 0, 0, 0)
        minimumWidth = 0
        minimumHeight = 0
        setOnClickListener { open() }
    }

    fun show(app: String?) {
        val next = normalize(app ?: "") ?: BLACK

        if (next != value || background !is RippleDrawable) {
            value = next
            background = swatch(next, chosen = false)
        }

        if (Build.VERSION.SDK_INT >= 30) stateDescription = value
    }

    override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(info)

        if (Build.VERSION.SDK_INT < 30) info.contentDescription = listOfNotNull(info.contentDescription, value).joinToString(", ")
    }

    override fun onDetachedFromWindow() {
        super.onDetachedFromWindow()
        dialog?.dismiss()
    }

    private fun open() {
        if (dialog?.isShowing == true) return
        val field = EditText(context)
        field.setText(value)
        field.isSingleLine = true
        field.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        field.filters = arrayOf(InputFilter.LengthFilter(BLACK.length))
        field.imeOptions = EditorInfo.IME_ACTION_DONE
        // A color is written from left to right in every language.
        field.textDirection = TEXT_DIRECTION_LTR
        field.gravity = Gravity.CENTER
        val space = pixels(16)
        val content =
            LinearLayout(context).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER_HORIZONTAL
                setPadding(space, space, space, 0)
                addView(palette())
                addView(field, LinearLayout.LayoutParams(pixels(160), ViewGroup.LayoutParams.WRAP_CONTENT))
            }
        val scroll =
            ScrollView(context).apply {
                addView(content)
                // Android would lay the grey of its focus highlight over every color.
                defaultFocusHighlightEnabled = false
            }
        val shown =
            AlertDialog
                .Builder(context)
                .setTitle(spoken(contentDescription))
                .setView(scroll)
                .setNegativeButton(android.R.string.cancel, null)
                .setPositiveButton(android.R.string.ok, null)
                .create()
        dialog = shown
        shown.setOnDismissListener { dialog = null }
        // Android lays its dialogs out for the language of the device, not of the app.
        shown.window?.decorView?.layoutDirection = layoutDirection
        shown.show()
        val done = shown.getButton(AlertDialog.BUTTON_POSITIVE)
        // Android's own listener would close the dialog on what is no color too.
        done.setOnClickListener {
            val color = normalize("${field.text}")

            // An example says what is wrong in every language.
            if (color == null) field.error = EXAMPLE else pick(color)
        }
        field.setOnEditorActionListener { _, _, _ -> done.performClick() }
    }

    private fun palette(): GridLayout =
        GridLayout(context).apply {
            columnCount = COLUMNS

            for (color in PALETTE) {
                val chosen = color == value
                val swatch =
                    Button(context).apply {
                        contentDescription = color
                        background = swatch(color, chosen)
                        isSelected = chosen
                        stateListAnimator = null
                        setOnClickListener { pick(color) }
                    }
                val params = GridLayout.LayoutParams()
                params.width = pixels(TOUCH)
                params.height = pixels(TOUCH)
                addView(swatch, params)
            }
        }

    private fun pick(color: String) {
        dialog?.dismiss()

        if (color != value) picked(color)
    }

    /** A filled square with a thin edge, so that a color like the page's shows, and a thick one when chosen. */
    private fun swatch(
        color: String,
        chosen: Boolean,
    ): RippleDrawable {
        val fill = Color.parseColor(color)
        val edge = if (Color.luminance(fill) > 0.4f) Color.BLACK else Color.WHITE
        val square =
            GradientDrawable().apply {
                setColor(fill)
                cornerRadius = pixels(4).toFloat()
                setStroke(pixels(1), 0xff808080.toInt())
            }
        val mark =
            GradientDrawable().apply {
                cornerRadius = pixels(2).toFloat()
                setStroke(if (chosen) pixels(3) else 0, edge)
            }
        val layers = LayerDrawable(arrayOf(square, mark))
        layers.setLayerInset(1, pixels(3), pixels(3), pixels(3), pixels(3))

        return RippleDrawable(
            android.content.res.ColorStateList
                .valueOf(edge and 0x40ffffff),
            layers,
            null,
        )
    }

    private fun pixels(points: Int) = (points * resources.displayMetrics.density).toInt()

    companion object {
        const val BLACK = "#000000"

        /** What a color looks like, shown at a field that holds none. */
        private const val EXAMPLE = "#2563eb"
        private const val COLUMNS = 6

        /** The size of a swatch, which a finger can hit. */
        private const val TOUCH = 48

        /** Greys, and two shades of each color around the wheel. */
        val PALETTE =
            listOf("#000000", "#404040", "#737373", "#a3a3a3", "#d4d4d4", "#ffffff") +
                listOf("#7f1d1d", "#7c2d12", "#713f12", "#365314", "#14532d", "#134e4a") +
                listOf("#dc2626", "#ea580c", "#eab308", "#65a30d", "#16a34a", "#0d9488") +
                listOf("#164e63", "#1e3a8a", "#312e81", "#4c1d95", "#701a75", "#831843") +
                listOf("#0891b2", "#2563eb", "#4f46e5", "#7c3aed", "#c026d3", "#db2777")

        /** `#rrggbb` in lowercase, also from `#rgb` or without the `#`, or null for what is no color. */
        fun normalize(text: String): String? {
            val digits = text.trim().removePrefix("#").lowercase()
            val full = if (digits.length == 3) digits.map { "$it$it" }.joinToString("") else digits

            return "#$full".takeIf { full.length == 6 && full.all { it in '0'..'9' || it in 'a'..'f' } }
        }
    }
}
