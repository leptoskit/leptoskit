package dev.leptoskit.mobile

import android.app.Activity
import android.app.Dialog
import android.content.Context
import android.content.ContextWrapper
import android.graphics.Color
import android.graphics.Rect
import android.graphics.drawable.ColorDrawable
import android.os.Build
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.Window
import android.widget.FrameLayout
import android.widget.PopupWindow
import org.json.JSONObject
import kotlin.math.abs

/** What a `Modal` or `Popover` shows, as `Element::modal` and `Element::popover` set it. */
internal data class OverlayState(
    val open: Boolean,
    /** The `id` of the element inside that takes focus when the overlay opens. */
    val initialFocus: String?,
    /** The `id` of the element a popover hangs from. */
    val anchor: String? = null,
) {
    companion object {
        fun fromJson(overlay: JSONObject) =
            OverlayState(
                overlay.optBoolean("open"),
                if (overlay.isNull("initial_focus")) null else overlay.getString("initial_focus"),
                if (overlay.isNull("anchor")) null else overlay.getString("anchor"),
            )
    }
}

/**
 * Back, Escape and a touch outside all end in `cancel`, which a dialog answers
 * by closing. A modal only asks: the app closes it with the next tree.
 */
internal class NativeModalDialog(
    context: Context,
    private val onCancel: () -> Unit,
) : Dialog(context) {
    init {
        requestWindowFeature(Window.FEATURE_NO_TITLE)
        setCanceledOnTouchOutside(true)
        // The app draws the dialog's own panel, corners and all.
        window?.setBackgroundDrawable(ColorDrawable(Color.TRANSPARENT))
    }

    override fun cancel() = onCancel()
}

/** The view an overlay's children go into, which knows the overlay it belongs to. */
internal class NativeOverlayContent(
    context: Context,
    val owner: NativeOverlayView,
) : FrameLayout(context) {
    init {
        clipChildren = false
    }

    /** The overlay has a window of its own, so its keys do not pass through the app's view. */
    override fun dispatchKeyEvent(event: KeyEvent): Boolean = owner.onKey?.invoke(this, event) == true || super.dispatchKeyEvent(event)

    /** Runs once the overlay's window takes input. */
    var ready: (() -> Unit)? = null

    override fun onWindowFocusChanged(hasWindowFocus: Boolean) {
        super.onWindowFocusChanged(hasWindowFocus)

        if (!hasWindowFocus) return
        val action = ready ?: return
        ready = null
        post { action() }
    }
}

/**
 * A `Modal` or `Popover`'s place in the tree.
 *
 * The view itself is gone from layout and holds nothing. What the overlay
 * holds goes into [content], which Android shows in a window of its own: a
 * modal's in a dialog, and a popover's in a popup window. Keeping a view in
 * the tree keeps every sibling at the index the batch gives it, and tells the
 * overlay when the tree has a window to show over.
 */
internal class NativeOverlayView(
    context: Context,
    private val hangs: Boolean,
    private val dismissed: () -> Unit,
) : FrameLayout(context) {
    /** Where the overlay's children go, and what its own style is applied to. */
    val content = NativeOverlayContent(context, this)
    var state: OverlayState? = null

    /** The view a popover hangs from. */
    var anchor: View? = null

    /** A `Tooltip`: a few words beside a control, with nothing inside to move to. */
    var hint = false

    /** The view joined a window, so an open overlay may now have somewhere to show. */
    var onWindowChange: (() -> Unit)? = null

    /** A hint opened over the window of the given view. */
    var onHint: ((View) -> Unit)? = null

    /** Offers a key pressed in the overlay's window to the app, which says whether it took it. */
    var onKey: ((ViewGroup, KeyEvent) -> Boolean)? = null

    /** A dialog's content view, as large as what the modal holds. A popup window takes [content] itself. */
    private val holder by lazy { FrameLayout(context).apply { addView(content) } }

    /** What the popup window hangs from, and how far from that view's lower left corner it is. */
    private var hangsFrom: Triple<View, Int, Int>? = null

    /** The overlay's frame, in pixels from the viewport's corner. */
    private val frame = Rect()

    /** Set while the renderer takes the window down, so that is not reported as a request to close. */
    private var closing = false
    var dialog: Dialog? = null
        private set
    var popup: PopupWindow? = null
        private set

    init {
        visibility = View.GONE
    }

    val showing: Boolean get() = dialog?.isShowing == true || popup?.isShowing == true

    /** An open popover that leaves input focus where it is, so Back does not reach it. */
    val leavesFocus: Boolean get() = popup?.let { it.isShowing && !it.isFocusable } == true

    /** Whether [view] is somewhere in what the overlay holds. */
    fun holds(view: View): Boolean = generateSequence(view.parent) { it.parent }.any { it === content }

    /**
     * Runs [action] once the overlay's window is up. TalkBack's cursor can only move to a view in a window
     * Android has already laid out.
     */
    fun whenReady(action: () -> Unit) {
        content.ready = action
    }

    /** Asks the app to close the overlay. */
    fun dismiss() = dismissed()

    /** Sets where layout put the overlay. A dialog shows only what the modal holds; a popup is this large. */
    fun place(
        left: Int,
        top: Int,
        width: Int,
        height: Int,
    ) {
        frame.set(left, top, left + width, top + height)
    }

    /** A dialog dims the screen behind it, so the backdrop a modal draws on the web has nothing to cover. */
    fun styled() {
        if (!hangs) content.background = null
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        // Not during the attach itself: a window cannot be added from inside one.
        post { onWindowChange?.invoke() }
    }

    /**
     * Shows the overlay if it is open and has somewhere to show, and takes it
     * down otherwise. Returns whether this call showed it. [viewport] is the
     * view whose corner layout measures from. With [leaveFocus] a popover
     * opens without taking input focus, as a list of suggestions does, and the
     * on-screen keyboard keeps writing in the field.
     */
    fun present(
        viewport: View,
        leaveFocus: Boolean = false,
    ): Boolean {
        if (state?.open != true || !isAttachedToWindow) {
            hide()

            return false
        }

        return if (hangs) showPopup(viewport, leaveFocus) else showDialog()
    }

    /** A modal covers the viewport. The dialog is as large as what it holds, on the side the app put that. */
    private fun showDialog(): Boolean {
        val held = Rect()

        for (index in 0 until content.childCount) {
            val child = content.getChildAt(index)
            val params = child.layoutParams as? LayoutParams ?: continue

            if (child.visibility != View.VISIBLE || params.width <= 0 || params.height <= 0) continue
            held.union(params.leftMargin, params.topMargin, params.leftMargin + params.width, params.topMargin + params.height)
        }
        val activity = generateSequence(context) { (it as? ContextWrapper)?.baseContext }.filterIsInstance<Activity>().firstOrNull()

        if (activity == null || held.isEmpty) {
            hide()

            return false
        }
        content.layoutParams =
            LayoutParams(frame.width(), frame.height(), Gravity.TOP or Gravity.LEFT).apply {
                leftMargin = -held.left
                topMargin = -held.top
            }
        val dialog =
            dialog ?: NativeModalDialog(activity, dismissed).also {
                it.setContentView(holder, ViewGroup.LayoutParams(held.width(), held.height()))
                dialog = it
            }
        holder.layoutParams =
            holder.layoutParams.apply {
                width = held.width()
                height = held.height()
            }
        dialog.window?.setLayout(held.width(), held.height())
        dialog.window?.setGravity(
            side(held.top, frame.height() - held.bottom, Gravity.TOP, Gravity.CENTER_VERTICAL, Gravity.BOTTOM) or
                side(held.left, frame.width() - held.right, Gravity.LEFT, Gravity.CENTER_HORIZONTAL, Gravity.RIGHT),
        )

        if (dialog.isShowing) return false
        dialog.show()

        return true
    }

    /** Which side the app put what the modal holds on, from the space it left [before] and [after] it. */
    private fun side(
        before: Int,
        after: Int,
        start: Int,
        center: Int,
        end: Int,
    ): Int =
        when {
            abs(before - after) <= 2 -> center
            before < after -> start
            else -> end
        }

    /** Layout has already placed the popover beside its anchor, so the popup window goes exactly there. */
    private fun showPopup(
        viewport: View,
        leaveFocus: Boolean,
    ): Boolean {
        if (frame.isEmpty) {
            hide()

            return false
        }
        content.layoutParams = LayoutParams(frame.width(), frame.height())

        if (Build.VERSION.SDK_INT >= 28) content.accessibilityPaneTitle = title()
        val popup =
            popup ?: PopupWindow(content, frame.width(), frame.height(), true).also { popup ->
                popup.setBackgroundDrawable(null)
                popup.animationStyle = 0
                popup.isOutsideTouchable = true
                // A touch outside asks the app, and the popup stays until the app closes it.
                popup.setTouchInterceptor { view, event ->
                    val outside =
                        event.actionMasked == MotionEvent.ACTION_OUTSIDE ||
                            (
                                event.actionMasked == MotionEvent.ACTION_DOWN &&
                                    (event.x < 0 || event.y < 0 || event.x >= view.width || event.y >= view.height)
                            )

                    if (outside) dismissed()
                    outside
                }
                // Back closes a popup window itself. The app is told, and the
                // popup comes back with the next batch if the app keeps it open.
                popup.setOnDismissListener { if (!closing) dismissed() }
                this.popup = popup
            }
        // Inside a dialog, the viewport's corner is that modal's content.
        val below = enclosing() ?: viewport
        val origin = IntArray(2)
        below.getLocationInWindow(origin)
        val left = origin[0] + frame.left
        val top = origin[1] + frame.top

        val opens = !popup.isShowing

        if (opens) {
            popup.isFocusable = !leaveFocus
            // Below the on-screen keyboard, whose touches would else count as outside the popup.
            popup.inputMethodMode = if (leaveFocus) PopupWindow.INPUT_METHOD_NEEDED else PopupWindow.INPUT_METHOD_FROM_FOCUSABLE
        }
        val anchor = anchor?.takeIf { it.isAttachedToWindow && it.rootView === below.rootView }

        if (anchor != null) {
            hang(popup, anchor, left, top)
        } else if (opens) {
            popup.showAtLocation(below, Gravity.NO_GRAVITY, left, top)
        }
        popup.update(left, top, frame.width(), frame.height())

        // TalkBack's cursor stays on the control a hint is about, and it passes over a window without focus.
        if (opens && hint) onHint?.invoke(below)

        return opens
    }

    /**
     * Ties the popup window to the view it hangs from. A screen reader then goes from that view into the popup
     * and back, and the popup moves along when the page scrolls. Android would scroll the page to make a
     * drop-down fit, so it gets its size afterwards: layout has already placed it.
     */
    private fun hang(
        popup: PopupWindow,
        anchor: View,
        left: Int,
        top: Int,
    ) {
        val corner = IntArray(2).also(anchor::getLocationInWindow)
        // A drop-down is measured from the anchor's lower left corner.
        val place = Triple(anchor, left - corner[0], top - corner[1] - anchor.height)

        if (popup.isShowing) {
            if (place != hangsFrom) popup.update(anchor, place.second, place.third, 0, 0)
        } else {
            popup.width = 0
            popup.height = 0
            popup.showAsDropDown(anchor, place.second, place.third, Gravity.TOP or Gravity.LEFT)
        }
        hangsFrom = place
    }

    /**
     * What a screen reader calls the popover's pane: the app's name for it, or for the menu or the list that is
     * all it holds. Android itself calls the window "Popup Window", and lets nobody change that.
     */
    fun title(): CharSequence? =
        generateSequence<View>(content) { (it as? ViewGroup)?.takeIf { group -> group.childCount == 1 }?.getChildAt(0) }
            .takeWhile { it is ViewGroup && !it.isClickable }
            .firstNotNullOfOrNull { it.contentDescription }

    /** The content of the overlay this one is inside, when that overlay is on screen. */
    private fun enclosing(): View? {
        var current = parent

        while (current != null) {
            if (current is NativeOverlayContent && current.owner.showing) return current
            current = current.parent
        }

        return null
    }

    /** Takes the overlay's window down without asking anyone. */
    fun hide() {
        closing = true
        dialog?.takeIf { it.isShowing }?.dismiss()
        popup?.takeIf { it.isShowing }?.dismiss()
        hangsFrom = null
        closing = false
    }
}
