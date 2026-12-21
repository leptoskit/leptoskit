package dev.leptoskit.mobile

import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.view.Gravity
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView

/**
 * The one update message quiet code push shows: a small card at the bottom of
 * the application announcing an eligible download. It
 * offers no way to restart, never takes focus or blocks the guest, takes its
 * colours from the Activity theme and night mode and its size from the font
 * scale. Dismissing it hides that download in every view.
 */
internal class NativeUpdateNotice(
    context: Context,
    announce: Boolean,
    onDismiss: () -> Unit,
) : LinearLayout(context) {
    companion object {
        /** Identifies the card and its action to tests; spoken text stays the visible words. */
        const val TAG = "leptoskit-update-notice"
        const val DISMISS_TAG = "leptoskit-update-dismiss"
        const val MESSAGE = "Update downloaded."
        private const val CORNER_DP = 16
        private const val ELEVATION_DP = 6
        private const val PADDING_DP = 8
        private const val MARGIN_DP = 16
        private const val MAXIMUM_WIDTH_DP = 440
        private const val TEXT_SP = 14f
        private const val LIGHT_LUMINANCE = 0.5f
        private const val NIGHT_SURFACE = 0xFF2B2930.toInt()
        private const val NIGHT_TEXT = 0xFFF4EFF4.toInt()
    }

    val dismiss = Button(context, null, android.R.attr.borderlessButtonStyle)

    init {
        tag = TAG
        val density = resources.displayMetrics.density
        val night = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
        var surface = context.themeColor(android.R.attr.colorBackgroundFloating, Color.WHITE)
        var text = context.themeColor(android.R.attr.textColorPrimary, Color.BLACK)

        // A light-only theme still gets a dark card at night, like the system's own surfaces.
        if (night && Color.luminance(surface) > LIGHT_LUMINANCE) {
            surface = NIGHT_SURFACE
            text = NIGHT_TEXT
        }

        orientation = HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        background =
            GradientDrawable().apply {
                cornerRadius = CORNER_DP * density
                setColor(surface)
            }
        elevation = ELEVATION_DP * density
        val padding = (PADDING_DP * density).toInt()
        setPadding(padding * 2, padding, padding, padding)

        if (announce && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) accessibilityPaneTitle = MESSAGE

        val message = TextView(context)
        message.text = MESSAGE
        message.textSize = TEXT_SP
        message.setTextColor(text)
        addView(message, LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f))

        dismiss.text = "Dismiss"
        dismiss.tag = DISMISS_TAG
        dismiss.isAllCaps = false
        dismiss.setTextColor(context.themeColor(android.R.attr.colorAccent, text))
        dismiss.setOnClickListener { onDismiss() }
        addView(dismiss, LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT))
    }

    /** Pins the card to the bottom centre of [stage], inset from its edges. */
    fun present(stage: FrameLayout) {
        val density = resources.displayMetrics.density
        val margin = (MARGIN_DP * density).toInt()
        val wide = resources.configuration.screenWidthDp > MAXIMUM_WIDTH_DP + 2 * MARGIN_DP
        val width = if (wide) (MAXIMUM_WIDTH_DP * density).toInt() else FrameLayout.LayoutParams.MATCH_PARENT
        val layout = FrameLayout.LayoutParams(width, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL)
        layout.setMargins(margin, margin, margin, margin)
        stage.addView(this, layout)
    }
}

/** A colour from the Activity theme, resolving colour state lists to their default. */
private fun Context.themeColor(
    attribute: Int,
    fallback: Int,
): Int {
    val values = obtainStyledAttributes(intArrayOf(attribute))

    return try {
        values.getColor(0, fallback)
    } finally {
        values.recycle()
    }
}
