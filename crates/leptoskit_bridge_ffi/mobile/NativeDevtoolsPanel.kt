package dev.leptoskit.mobile

import android.content.Context
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.text.InputType
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.RadioButton
import android.widget.ScrollView
import android.widget.TextView
import org.json.JSONArray
import org.json.JSONObject
import kotlin.math.abs
import kotlin.math.max

/** A button of a [NativePanel]. */
internal data class NativePanelButton(
    /** The name the runtime knows it by. */
    val id: String,
    val label: String,
    /** Whether it is the choice that is on, or the button to press next. */
    val strong: Boolean,
)

/** What the DevTools hub has to say to whoever holds the phone, as `lk_devtools_overlay` gives it. */
internal data class NativePanel(
    val caption: String,
    val title: String,
    val text: String,
    val choices: List<NativePanelButton>,
    /** What an empty field shows, when there is something to write. */
    val field: String?,
    val buttons: List<NativePanelButton>,
) {
    companion object {
        fun read(panel: JSONObject): NativePanel =
            NativePanel(
                panel.optString("caption"),
                panel.optString("title"),
                panel.optString("text"),
                buttons(panel.optJSONArray("choices")),
                if (panel.has("field")) panel.getString("field") else null,
                buttons(panel.optJSONArray("buttons")),
            )

        private fun buttons(list: JSONArray?): List<NativePanelButton> =
            List(list?.length() ?: 0) { index ->
                val button = list!!.getJSONObject(index)
                NativePanelButton(button.getString("id"), button.getString("label"), button.optBoolean("strong"))
            }
    }
}

/**
 * The panel of a guided review: a card over the app that says what to look at,
 * switches between the versions, and takes comments. What it says and what its
 * buttons do is the hub's to decide, so this only draws it.
 *
 * Its header folds it away and unfolds it, and drags it to the other edge of the
 * screen when it covers what you want to see. Each version of an app is a new
 * view, so both are kept for the process.
 */
internal class NativeDevtoolsPanel(
    context: Context,
    /** Tells the hub which button was pressed, and what the field had in it. */
    private val press: (String, String) -> Unit,
) : LinearLayout(context) {
    private val unit = resources.displayMetrics.density
    private val night = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
    private val surface = if (night) 0xFF211F26.toInt() else Color.WHITE
    private val ink = if (night) 0xFFF4EFF4.toInt() else 0xFF1B1A1F.toInt()
    private val quiet = if (night) 0xFFC9C4D0.toInt() else 0xFF5B5867.toInt()
    private val wash = if (night) 0xFF3A3741.toInt() else 0xFFEDEBF0.toInt()

    val header = LinearLayout(context)
    private val caption = words(13f, quiet)
    private val fold = words(13f, ink)
    private val body = Body(context)
    private val title = words(17f, ink)
    private val text = words(15f, ink)
    val choices = Row(context, 0)
    val field = EditText(context)
    val buttons = Row(context, dp(8))

    private var shown: NativePanel? = null
    private var pressedAt = 0L

    /** How much of the parent the keyboard covers. */
    private var covered = 0
    private val location = IntArray(2)

    init {
        orientation = VERTICAL
        // What isn't a button here still isn't the app's.
        isClickable = true
        background = rounded(surface, CORNER_DP).apply { setStroke(max(1, dp(1)), wash) }
        elevation = ELEVATION_DP * unit

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) accessibilityPaneTitle = "Review"

        header.gravity = Gravity.CENTER_VERTICAL
        header.minimumHeight = dp(TOUCH_DP)
        header.setPadding(dp(16), 0, dp(16), 0)
        header.addView(caption, LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f))
        fold.typeface = Typeface.DEFAULT_BOLD
        fold.setPadding(dp(12), 0, 0, 0)
        header.addView(fold)
        header.setOnClickListener {
            folded = !folded
            arrange()
        }
        header.setOnTouchListener(Drag())
        header.accessibilityDelegate = Move()
        addView(header, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))

        title.typeface = Typeface.DEFAULT_BOLD
        title.accessibilityLiveRegion = ACCESSIBILITY_LIVE_REGION_POLITE
        text.accessibilityLiveRegion = ACCESSIBILITY_LIVE_REGION_POLITE
        text.setPadding(0, dp(4), 0, 0)
        text.setLineSpacing(0f, 1.15f)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) title.isAccessibilityHeading = true

        body.column.addView(title)
        body.column.addView(text)
        addView(body, spaced(0))

        choices.background = rounded(wash, CONTROL_CORNER_DP)
        choices.setPadding(dp(3), dp(3), dp(3), dp(3))
        addView(choices, spaced(12))

        field.setTextColor(ink)
        field.setHintTextColor(quiet)
        field.textSize = 16f
        field.background = rounded(wash, CONTROL_CORNER_DP)
        field.setPadding(dp(12), dp(10), dp(12), dp(10))
        field.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or InputType.TYPE_TEXT_FLAG_MULTI_LINE
        field.gravity = Gravity.TOP or Gravity.START
        field.minLines = 2
        field.maxLines = 4
        addView(field, spaced(12))
        addView(buttons, spaced(12))
    }

    /** Lies over everything in [root]. */
    fun attach(root: FrameLayout) {
        root.addView(this, FrameLayout.LayoutParams(FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT))
        arrange()
    }

    /** Says what [panel] says. The field keeps its words for as long as there is one. */
    fun show(panel: NativePanel) {
        follow()
        val before = shown

        if (panel == before) return
        shown = panel
        pressedAt = 0
        caption.set(panel.caption)
        title.set(panel.title)
        text.set(panel.text)
        fill(choices, panel.choices, ::Choice)
        fill(buttons, panel.buttons, ::Action)
        field.hint = panel.field

        if (panel.field != null && before?.field == null) field.text.clear()

        if (panel.field == null && before?.field != null) (parent as? ViewGroup)?.let { dismissEditor(it, field) }
        arrange()

        if (panel.field != null && before?.field == null) write()
    }

    /** Keeps above the keyboard, which can come and go without telling a view this deep. */
    private fun follow() {
        val covering = keyboard()

        if (covering == covered) return
        covered = covering
        arrange()
    }

    private fun keyboard(): Int {
        val around = parent as? View

        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R || around == null) return 0
        val height = rootWindowInsets?.getInsets(WindowInsets.Type.ime())?.bottom ?: 0

        if (height == 0) return 0
        around.getLocationInWindow(location)

        return max(0, height - (rootView.height - location[1] - around.height))
    }

    /** Puts the keyboard in the field. */
    private fun write() {
        field.requestFocus()
        field.post { context.getSystemService(InputMethodManager::class.java)?.showSoftInput(field, 0) }
    }

    /** Shows the parts that have something to say, at the edge it was last put. */
    private fun arrange() {
        val panel = shown
        // What asks for words can't be answered folded away.
        val isFolded = folded && panel?.field == null
        // Above the keyboard of a phone held sideways there is room for the field and the buttons.
        val isTight = panel?.field != null && resources.configuration.screenHeightDp < COMPACT_HEIGHT_DP
        header.visibility = visible(!isTight)
        fold.text = if (isFolded) "Show" else "Hide"
        fold.visibility = if (panel?.field == null) VISIBLE else GONE
        body.visibility = visible(!isFolded && !isTight && panel != null && (panel.title.isNotEmpty() || panel.text.isNotEmpty()))
        choices.visibility = visible(!isFolded && !isTight && choices.childCount > 0)
        field.visibility = visible(panel?.field != null)
        buttons.visibility = visible(!isFolded && buttons.childCount > 0)
        setPadding(0, 0, 0, if (isFolded) 0 else dp(16))

        val layout = layoutParams as? FrameLayout.LayoutParams ?: return
        val margin = dp(MARGIN_DP)
        val wide = resources.configuration.screenWidthDp > MAXIMUM_WIDTH_DP + 2 * MARGIN_DP
        layout.width =
            when {
                isFolded -> FrameLayout.LayoutParams.WRAP_CONTENT
                wide -> dp(MAXIMUM_WIDTH_DP)
                else -> FrameLayout.LayoutParams.MATCH_PARENT
            }
        layout.gravity = Gravity.CENTER_HORIZONTAL or if (atTop) Gravity.TOP else Gravity.BOTTOM
        layout.setMargins(margin, margin, margin, margin + covered)
        layoutParams = layout
    }

    override fun onConfigurationChanged(configuration: Configuration) {
        super.onConfigurationChanged(configuration)
        arrange()
    }

    private fun visible(yes: Boolean) = if (yes) VISIBLE else GONE

    /** Long words scroll, so the buttons are always on the screen. */
    override fun onMeasure(
        widthMeasureSpec: Int,
        heightMeasureSpec: Int,
    ) {
        val room = MeasureSpec.getSize(heightMeasureSpec)
        body.most = room * 2 / 5
        super.onMeasure(widthMeasureSpec, MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED))

        if (measuredHeight <= room) return
        body.most = max(0, body.measuredHeight - (measuredHeight - room))
        super.onMeasure(widthMeasureSpec, heightMeasureSpec)
    }

    /** Gives [row] a view for each of [wanted], keeping the ones it has so that TalkBack's cursor stays. */
    private fun fill(
        row: Row,
        wanted: List<NativePanelButton>,
        make: () -> Pressed,
    ) {
        while (row.childCount > wanted.size) row.removeViewAt(row.childCount - 1)

        wanted.forEachIndexed { index, button ->
            val view = row.getChildAt(index) as? Pressed ?: make().also(row::addView)
            view.show(button)
        }
    }

    private fun pressed(button: String) {
        val now = SystemClock.uptimeMillis()

        // The answer is on its way, and a second tap would do the next thing too.
        if (pressedAt != 0L && now - pressedAt < ANSWER_MS) return
        pressedAt = now
        press(button, if (shown?.field == null) "" else field.text.toString())
    }

    private fun words(
        size: Float,
        color: Int,
    ) = TextView(context).apply {
        textSize = size
        setTextColor(color)
    }

    private fun TextView.set(words: String) {
        // A live region speaks whenever its text is set.
        if (text.toString() != words) text = words
        visibility = visible(words.isNotEmpty())
    }

    private fun spaced(above: Int) =
        LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT).apply {
            setMargins(dp(16), dp(above), dp(16), 0)
        }

    private fun dp(value: Int) = (value * unit).toInt()

    private fun rounded(
        color: Int,
        corner: Int,
    ) = GradientDrawable().apply {
        cornerRadius = corner * unit
        setColor(color)
    }

    /** A button of the panel, which looks the same whatever the app's theme is. */
    private abstract inner class Pressed : Button(context, null, 0) {
        private var id = ""

        init {
            isAllCaps = false
            isClickable = true
            isFocusable = true
            gravity = Gravity.CENTER
            textSize = 15f
            typeface = Typeface.DEFAULT_BOLD
            setPadding(dp(10), dp(8), dp(10), dp(8))
            setOnClickListener { pressed(id) }
        }

        fun show(button: NativePanelButton) {
            id = button.id

            if (text.toString() != button.label) text = button.label
            paint(button.strong)
        }

        protected abstract fun paint(strong: Boolean)

        protected fun fill(color: Int) {
            val shape = rounded(color, CONTROL_CORNER_DP)
            background = RippleDrawable(ColorStateList.valueOf(quiet and 0x33FFFFFF), shape, rounded(Color.WHITE, CONTROL_CORNER_DP))
        }
    }

    private inner class Action : Pressed() {
        init {
            minimumHeight = dp(TOUCH_DP)
        }

        override fun paint(strong: Boolean) {
            fill(if (strong) ink else wash)
            setTextColor(if (strong) surface else ink)
        }
    }

    /** One of a few things of which one is on. */
    private inner class Choice : Pressed() {
        private var on = false

        init {
            minimumHeight = dp(TOUCH_DP)
        }

        override fun paint(strong: Boolean) {
            on = strong
            fill(if (strong) surface else wash)
            setTextColor(if (strong) ink else quiet)
        }

        override fun getAccessibilityClassName(): CharSequence = RadioButton::class.java.name

        override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
            super.onInitializeAccessibilityNodeInfo(info)
            info.isCheckable = true
            info.isChecked = on
        }
    }

    /** The title and the text, which scroll when they are longer than there is room for. */
    private class Body(
        context: Context,
    ) : ScrollView(context) {
        val column = LinearLayout(context).apply { orientation = VERTICAL }
        var most = Int.MAX_VALUE

        init {
            addView(column, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
        }

        override fun onMeasure(
            widthMeasureSpec: Int,
            heightMeasureSpec: Int,
        ) = super.onMeasure(widthMeasureSpec, MeasureSpec.makeMeasureSpec(most, MeasureSpec.AT_MOST))
    }

    /**
     * Buttons side by side, sharing the width that is left. With large text they
     * don't fit, and are below each other instead.
     */
    class Row(
        context: Context,
        private val gap: Int,
    ) : ViewGroup(context) {
        private var stacked = false

        override fun onMeasure(
            widthMeasureSpec: Int,
            heightMeasureSpec: Int,
        ) {
            val width = MeasureSpec.getSize(widthMeasureSpec) - paddingLeft - paddingRight
            val free = MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED)
            val views = List(childCount, ::getChildAt)
            views.forEach { it.measure(free, free) }
            val left = width - views.sumOf { it.measuredWidth } - gap * (views.size - 1)
            stacked = left < 0

            for (view in views) {
                val wide = if (stacked) width else view.measuredWidth + left / views.size
                view.measure(MeasureSpec.makeMeasureSpec(wide, MeasureSpec.EXACTLY), free)
            }

            val height =
                if (stacked) views.sumOf { it.measuredHeight } + gap * (views.size - 1) else views.maxOfOrNull { it.measuredHeight } ?: 0
            setMeasuredDimension(MeasureSpec.getSize(widthMeasureSpec), height + paddingTop + paddingBottom)
        }

        override fun onLayout(
            changed: Boolean,
            left: Int,
            top: Int,
            right: Int,
            bottom: Int,
        ) {
            val turned = layoutDirection == LAYOUT_DIRECTION_RTL
            var x = paddingLeft
            var y = paddingTop

            for (index in 0 until childCount) {
                val view = getChildAt(if (turned && !stacked) childCount - 1 - index else index)
                view.layout(x, y, x + view.measuredWidth, y + view.measuredHeight)

                if (stacked) y += view.measuredHeight + gap else x += view.measuredWidth + gap
            }
        }
    }

    /** Drags the panel by its header, to the edge it is let go nearest to. */
    private inner class Drag : OnTouchListener {
        private val slop = ViewConfiguration.get(context).scaledTouchSlop
        private var from = 0f
        private var dragging = false

        override fun onTouch(
            view: View,
            event: MotionEvent,
        ): Boolean {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    from = event.rawY
                    dragging = false
                }

                MotionEvent.ACTION_MOVE -> {
                    if (!dragging && abs(event.rawY - from) > slop) {
                        dragging = true
                        // It is no tap any more.
                        val cancel = MotionEvent.obtain(event).apply { action = MotionEvent.ACTION_CANCEL }
                        view.onTouchEvent(cancel)
                        cancel.recycle()
                    }

                    if (dragging) translationY = event.rawY - from
                }

                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    if (dragging) {
                        val height = (parent as? ViewGroup)?.height ?: 0
                        move(top + translationY + this@NativeDevtoolsPanel.height / 2f < height / 2f)
                    }
                }
            }

            return dragging
        }
    }

    private fun move(up: Boolean) {
        atTop = up
        translationY = 0f
        arrange()
    }

    /** What dragging does, for somebody who can't. */
    private inner class Move : AccessibilityDelegate() {
        override fun onInitializeAccessibilityNodeInfo(
            host: View,
            info: AccessibilityNodeInfo,
        ) {
            super.onInitializeAccessibilityNodeInfo(host, info)
            info.className = Button::class.java.name
            val label = if (atTop) "Move to the bottom" else "Move to the top"
            info.addAction(AccessibilityNodeInfo.AccessibilityAction(MOVE, label))
        }

        override fun performAccessibilityAction(
            host: View,
            action: Int,
            arguments: Bundle?,
        ): Boolean {
            if (action != MOVE) return super.performAccessibilityAction(host, action, arguments)
            move(!atTop)

            return true
        }
    }

    companion object {
        /** Whether only the header shows. */
        var folded = false

        /** Whether it is at the top of the screen. */
        var atTop = false

        private const val MOVE = 0x01000001
        private const val CORNER_DP = 20
        private const val CONTROL_CORNER_DP = 12
        private const val ELEVATION_DP = 10
        private const val MARGIN_DP = 12
        private const val MAXIMUM_WIDTH_DP = 440
        private const val COMPACT_HEIGHT_DP = 480
        private const val TOUCH_DP = 48

        /** How long the hub has to answer a button before it can be pressed again. */
        private const val ANSWER_MS = 1000L
    }
}
