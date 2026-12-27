package dev.leptoskit.mobile

import android.app.Activity
import android.app.Dialog
import android.content.Context
import android.content.ContextWrapper
import android.graphics.Color
import android.graphics.Point
import android.graphics.Rect
import android.graphics.drawable.ColorDrawable
import android.os.Build
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.ViewTreeObserver
import android.view.Window
import android.view.WindowManager
import android.view.accessibility.AccessibilityManager
import android.widget.FrameLayout
import android.widget.PopupWindow
import org.json.JSONObject
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * Which side of its anchor a popover opens on, and which edges line up, as in Rust's `Placement` and in its
 * order. The start edge is the right one in a right-to-left popover.
 */
internal enum class OverlayPlacement(
    private val above: Boolean,
    /** How much of the room left beside the popover is on its start side. */
    private val along: Float,
) {
    BELOW_START(false, 0f),
    BELOW(false, 0.5f),
    BELOW_END(false, 1f),
    ABOVE_START(true, 0f),
    ABOVE(true, 0.5f),
    ABOVE_END(true, 1f),
    ;

    /**
     * The upper left corner of a popover beside [anchor]. One with no room on its side goes to the other side
     * when that has room, and it stays inside [visible], the part of the window a person can see. One that is
     * open stays on the side it [isAbove] or below on while it fits there, or a list that gets shorter would jump.
     */
    fun corner(
        anchor: Rect,
        width: Int,
        height: Int,
        visible: Rect,
        rtl: Boolean,
        isAbove: Boolean? = null,
    ): Point {
        val left = anchor.left + ((anchor.width() - width) * if (rtl) 1 - along else along).roundToInt()
        val over = anchor.top - height
        val fitsAbove = over >= visible.top
        val fitsBelow = anchor.bottom + height <= visible.bottom
        val top = if (fitsAbove && ((isAbove ?: above) || !fitsBelow)) over else anchor.bottom

        return Point(
            left.coerceAtMost(visible.right - width).coerceAtLeast(visible.left),
            top.coerceAtMost(visible.bottom - height).coerceAtLeast(visible.top),
        )
    }

    companion object {
        fun named(name: String): OverlayPlacement = entries.firstOrNull { it.name.equals(name, ignoreCase = true) } ?: BELOW_START
    }
}

/** What a `Modal` or `Popover` shows, as `Element::modal` and `Element::popover` set it. */
internal data class OverlayState(
    val open: Boolean,
    /** The `id` of the element inside that takes focus when the overlay opens. */
    val initialFocus: String?,
    /** The `id` of the element a popover hangs from. */
    val anchor: String? = null,
    val placement: OverlayPlacement = OverlayPlacement.BELOW_START,
) {
    companion object {
        fun fromJson(overlay: JSONObject) =
            OverlayState(
                overlay.optBoolean("open"),
                if (overlay.isNull("initial_focus")) null else overlay.getString("initial_focus"),
                if (overlay.isNull("anchor")) null else overlay.getString("anchor"),
                OverlayPlacement.named(overlay.optString("placement")),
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

    /** Whether the popover reads from the right, so that its start edge is the right one. */
    var rtl = false

    /** A `Tooltip`: a few words beside a control, with nothing inside to move to. */
    var hint = false

    /** The view joined a window, so an open overlay may now have somewhere to show. */
    var onWindowChange: (() -> Unit)? = null

    /** A popover that had input focus closed, and the given view is what it hung from. */
    var onReturn: ((View) -> Unit)? = null

    /** A hint opened over the window of the given view. */
    var onHint: ((View) -> Unit)? = null

    /** Offers a key pressed in the overlay's window to the app, which says whether it took it. */
    var onKey: ((ViewGroup, KeyEvent) -> Boolean)? = null

    /** A dialog's content view, as large as what the modal holds. A popup window takes [content] itself. */
    private val holder by lazy { FrameLayout(context).apply { addView(content) } }

    /** What the popup window hangs from, and how far from that view's lower left corner it is. */
    private var hangsFrom: Triple<View, Int, Int>? = null

    /** The view whose corner layout measures an open popover from. */
    private var below: View? = null

    /** Where the popup window was last put, in its parent window. */
    private val placed = Rect()

    /** Whether the popup window is above its anchor. */
    private var isAbove = false

    /** Keeps an open popover beside its anchor while that moves, as when the on-screen keyboard opens. */
    private val follow =
        ViewTreeObserver.OnPreDrawListener {
            settle()
            true
        }

    /**
     * Android moves an anchored popup window itself after a scroll. It leaves out how far the page has been
     * panned for the on-screen keyboard, so the popover is put back.
     */
    private val scrolled =
        ViewTreeObserver.OnScrollChangedListener {
            placed.setEmpty()
            settle()
        }
    private var followed: ViewTreeObserver? = null

    /** The overlay's frame, in pixels from the viewport's corner. */
    private val frame = Rect()

    private val screenReaders = context.getSystemService(AccessibilityManager::class.java)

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

    /** Shows the popup window, or moves it to where it belongs now. */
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
                    val beside = event.actionMasked == MotionEvent.ACTION_OUTSIDE
                    val outside =
                        beside ||
                            (
                                event.actionMasked == MotionEvent.ACTION_DOWN &&
                                    (event.x < 0 || event.y < 0 || event.x >= view.width || event.y >= view.height)
                            )

                    if (outside && !(beside && isForAnchor(event))) dismissed()
                    // Taken either way: a popup window closes itself on a touch outside that nobody takes.
                    outside
                }
                // Back closes a popup window itself. The app is told, and the
                // popup comes back with the next batch if the app keeps it open.
                popup.setOnDismissListener {
                    unfollow()

                    if (popup.isFocusable) hangsFrom?.first?.let { onReturn?.invoke(it) }

                    if (!closing) dismissed()
                }
                this.popup = popup
            }
        // Inside a dialog, the viewport's corner is that modal's content.
        val below = enclosing() ?: viewport
        this.below = below
        val opens = !popup.isShowing

        if (opens) {
            popup.isFocusable = !leaveFocus
            // Below the on-screen keyboard, whose touches would else count as outside the popup.
            popup.inputMethodMode = if (leaveFocus) PopupWindow.INPUT_METHOD_NEEDED else PopupWindow.INPUT_METHOD_FROM_FOCUSABLE
        }
        settle()

        if (opens) {
            followed =
                below.viewTreeObserver.also {
                    it.addOnPreDrawListener(follow)
                    // After Android's own listener, which showing the popup window has just added.
                    it.addOnScrollChangedListener(scrolled)
                }
        }

        // TalkBack's cursor stays on the control a hint is about, and it passes over a window without focus.
        if (opens && hint) onHint?.invoke(below)

        return opens
    }

    /**
     * Puts the popup window beside its anchor as the screen shows that now. Layout knows neither how far Android
     * has moved the page for the on-screen keyboard nor what the keyboard covers. Without an anchor in this
     * window the popover goes where layout put it.
     */
    private fun settle() {
        val popup = popup ?: return
        val below = below?.takeIf { it.isAttachedToWindow } ?: return
        val anchor = anchor?.takeIf { it.isAttachedToWindow && it.rootView === below.rootView }
        val page = inWindow(below)
        val corner =
            if (anchor == null) {
                Point(page.left + frame.left, page.top + frame.top)
            } else {
                val placement = state?.placement ?: OverlayPlacement.BELOW_START
                val beside = inWindow(anchor)
                val isAbove = if (popup.isShowing) isAbove else null
                placement
                    .corner(beside, frame.width(), frame.height(), visible(below, page), rtl, isAbove)
                    .also { this.isAbove = it.y < beside.top }
            }
        val place = Rect(corner.x, corner.y, corner.x + frame.width(), corner.y + frame.height())

        if (popup.isShowing && place == placed && anchor === hangsFrom?.first && !moved()) return

        if (anchor != null) {
            hang(popup, anchor, place.left, place.top)
        } else if (!popup.isShowing) {
            popup.showAtLocation(below, Gravity.NO_GRAVITY, place.left, place.top)
        }
        popup.update(place.left, place.top, place.width(), place.height())
        placed.set(place)
    }

    /**
     * Whether Android has moved the popup window from where it was put. It does so to one that hangs from a view
     * after a layout, and goes by where that view would be if the page had not made room for the keyboard.
     */
    private fun moved(): Boolean {
        val window = content.rootView.layoutParams as? WindowManager.LayoutParams ?: return false

        return window.x != placed.left || window.y != placed.top
    }

    private fun unfollow() {
        followed?.takeIf { it.isAlive }?.let {
            it.removeOnPreDrawListener(follow)
            it.removeOnScrollChangedListener(scrolled)
        }
        followed = null
    }

    /** Where a view is in its window. */
    private fun inWindow(view: View): Rect {
        val corner = IntArray(2).also(view::getLocationInWindow)

        return Rect(corner[0], corner[1], corner[0] + view.width, corner[1] + view.height)
    }

    /** The part of [page] that neither the system nor the on-screen keyboard covers, in its window. */
    private fun visible(
        below: View,
        page: Rect,
    ): Rect {
        val onScreen = IntArray(2).also(below::getLocationOnScreen)
        val shown = Rect().also(below::getWindowVisibleDisplayFrame)
        shown.offset(page.left - onScreen[0], page.top - onScreen[1])

        return if (shown.intersect(page)) shown else page
    }

    /**
     * Whether a touch presses the control the popover hangs from. A popover that leaves input focus alone lets the
     * touch through to that control, which answers it itself.
     *
     * With TalkBack on ([explored]) a double tap anywhere presses what its cursor is on, and Android says that
     * the tap was at 0, 0. The cursor tells what is pressed, which may be something in the popover too.
     */
    internal fun isForAnchor(
        event: MotionEvent,
        explored: Boolean = screenReaders?.isTouchExplorationEnabled == true,
    ): Boolean {
        val anchor = anchor ?: return false

        if (explored && (hasCursor(anchor) || hasCursor(content))) return true

        if (!anchor.isAttachedToWindow) return false
        val corner = IntArray(2).also(anchor::getLocationOnScreen)
        val x = event.rawX - corner[0]
        val y = event.rawY - corner[1]

        return x >= 0 && y >= 0 && x < anchor.width && y < anchor.height
    }

    /** Whether TalkBack's cursor is on a view or on something in it. */
    private fun hasCursor(view: View): Boolean =
        view.isAccessibilityFocused || (view is ViewGroup && (0 until view.childCount).any { hasCursor(view.getChildAt(it)) })

    /**
     * Ties the popup window to the view it hangs from. A screen reader then goes from that view into the popup
     * and back, and the popup moves along when the page scrolls. Android would scroll the page to make a
     * drop-down fit, so it gets its size afterwards: [settle] has already found where it fits.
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
        unfollow()
        hangsFrom = null
        closing = false
    }
}
