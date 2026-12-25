package dev.leptoskit.widgets

import android.app.Activity
import android.app.Dialog
import android.content.Context
import android.content.ContextWrapper
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.DashPathEffect
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.Typeface
import android.graphics.drawable.Animatable
import android.graphics.drawable.ColorDrawable
import android.graphics.drawable.Drawable
import android.graphics.fonts.FontStyle
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Looper
import android.text.Editable
import android.text.InputFilter
import android.text.InputType
import android.text.Layout
import android.text.SpannableString
import android.text.Spanned
import android.text.StaticLayout
import android.text.TextDirectionHeuristic
import android.text.TextDirectionHeuristics
import android.text.TextPaint
import android.text.TextWatcher
import android.text.style.LineHeightSpan
import android.util.DisplayMetrics
import android.util.TypedValue
import android.view.ContextThemeWrapper
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.Window
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.CheckBox
import android.widget.CompoundButton
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.ImageView
import android.widget.PopupWindow
import android.widget.ProgressBar
import android.widget.RadioButton
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.Switch
import android.widget.TextView
import android.widget.ToggleButton
import org.json.JSONArray
import org.json.JSONObject
import java.io.Closeable
import java.nio.ByteBuffer
import java.time.Duration
import java.util.Collections
import java.util.WeakHashMap
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sqrt

/** Owns Android Views for exactly one Rust NativeBackend, on the UI thread. */
class WidgetHost(
    private val context: Context,
) : Closeable {
    val density: Float = context.resources.displayMetrics.density

    /** How much larger than usual the user wants body text, from Android's font size setting. */
    val textScale: Float
        get() = TextLayout.scale(context.resources.displayMetrics)
    private val nodes = linkedMapOf<Long, Node>()

    /** The roles the app gives its views, and how many there are of an item in all. */
    private val roles = WeakHashMap<View, String>()
    private val setSizes = WeakHashMap<View, Int>()

    /** What each live region says, or `null` for one that has just come. */
    private val regions = WeakHashMap<View, String?>()

    /**
     * The polite regions whose words are still those they came with. That is no
     * news, so TalkBack takes them for plain text, and a screen that opens with
     * a status line doesn't read it out.
     */
    private val quiet = Collections.newSetFromMap(WeakHashMap<View, Boolean>())
    private var handle = 0L
    private var applying = 0
    private var dark = false
    private var foreground = true
    private var closed = false
    private var suspendedFocus: Long? = null

    init {
        TextLayout.follow(context.resources.configuration)
    }

    private var mountedRoot: RootMount? = null

    private class RootMount(
        val id: Long,
        val container: FrameLayout,
        val view: ExactGroup,
    )

    private class Node(
        val id: Long,
        val kind: String,
        val outer: ExactGroup,
        val control: View?,
        val content: ExactGroup,
        var props: JSONObject,
        val scroll: ScrollParts? = null,
    ) {
        val nativeBackground: Drawable? = control?.background
        var imageSource: String? = null
        var riveBitmap: Bitmap? = null
        var parent: Long? = null
        var keyListener: android.text.method.KeyListener? = null
        val children = mutableListOf<Long>()

        /** Set for a `Modal` or `Popover`: Android shows its view in a window of its own. */
        var presented: Presented? = null
    }

    /**
     * The window of a `Modal` (a dialog) or a `Popover` (a popup window), and
     * the view inside it that holds the node's own. The node's view is never
     * a child of its parent's.
     */
    private class Presented(
        val frame: FrameLayout,
    ) {
        var dialog: Dialog? = null
        var popup: PopupWindow? = null

        /** Set while the host takes the window down, so that is not reported as a request to close. */
        var closing = false
        val showing: Boolean get() = dialog?.isShowing == true || popup?.isShowing == true
    }

    /**
     * Back, Escape and a touch outside all end in `cancel`, which a dialog
     * answers by closing. A modal only asks: the app closes it with the next
     * tree.
     */
    private class ModalDialog(
        context: Context,
        private val onCancel: () -> Unit,
    ) : Dialog(context) {
        init {
            requestWindowFeature(Window.FEATURE_NO_TITLE)
            setCanceledOnTouchOutside(true)
            // The app draws the dialog's own panel, corners and all.
            window?.setBackgroundDrawable(ColorDrawable(android.graphics.Color.TRANSPARENT))
        }

        override fun cancel() = onCancel()
    }

    private class ScrollParts(
        val horizontal: HorizontalScrollView,
        val vertical: ScrollView,
    )

    fun checkUiThread() {
        check(Looper.myLooper() === Looper.getMainLooper()) { "WidgetHost must run on the UI thread" }
        check(!closed) { "WidgetHost is closed" }
    }

    fun bind(value: Long) {
        checkUiThread()
        check(handle == 0L) { "WidgetHost already has an owner" }
        handle = value
    }

    /** Exact Yoga outer allocation. Null means the node has been deleted. */
    fun view(id: Long): View? = nodes[id]?.outer

    /** The actual Android widget, available to native hosts and verification. */
    fun control(id: Long): View? = nodes[id]?.control

    /** Whether a `Modal`'s dialog or a `Popover`'s popup is on screen. Null for any other node. */
    fun overlayShown(id: Long): Boolean? = nodes[id]?.presented?.showing

    /** A `Modal`'s dialog, once it has been shown. */
    fun overlayDialog(id: Long): Dialog? = nodes[id]?.presented?.dialog

    /** A `Popover`'s popup window, once it has been shown. */
    fun overlayPopup(id: Long): PopupWindow? = nodes[id]?.presented?.popup

    /** Effective native visibility includes ancestor clipping and scrolling. */
    fun riveVisible(id: Long): Boolean {
        checkUiThread()

        val view = nodes[id]?.control ?: return false
        return foreground && view.isShown && view.getGlobalVisibleRect(Rect())
    }

    /** Copies a borrowed read-only native frame once into reusable bitmap storage. */
    fun presentRive(
        id: Long,
        width: Int,
        height: Int,
        pixels: ByteBuffer,
    ): Boolean {
        checkUiThread()
        require(width in 1..4096 && height in 1..4096 && width.toLong() * height <= 4_194_304)
        require(pixels.remaining().toLong() == width.toLong() * height * 4)

        val node = nodes[id] ?: return false

        if (node.kind != "rive") return false
        val image = node.control as? ImageView ?: return false
        var bitmap = node.riveBitmap

        if (bitmap == null || bitmap.width != width || bitmap.height != height) {
            bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            bitmap.density = Bitmap.DENSITY_NONE
            bitmap.setPremultiplied(true)
            node.riveBitmap = bitmap
            image.setImageBitmap(bitmap)
        }

        bitmap.copyPixelsFromBuffer(pixels)
        image.invalidate()

        return true
    }

    /** Mounts only the owned root, using its physical Yoga frame in pixels. */
    fun mount(
        rootId: Long?,
        container: FrameLayout,
    ) {
        checkUiThread()
        suppress {
            val root = rootId?.let { checkNotNull(nodes[it]) { "Unknown native root $it" } }
            val previous = mountedRoot

            if (previous?.view !== root?.outer || previous?.container !== container) {
                previous?.let {
                    it.view.routesPointers = false
                    it.view.pointerRouter = null
                    (it.view.parent as? ViewGroup)?.removeView(it.view)
                }
                mountedRoot = root?.let { RootMount(it.id, container, it.outer) }

                if (root != null) {
                    root.outer.routesPointers = true
                    root.outer.pointerRouter = { event -> routePointer(root.outer, event) }
                    container.addView(root.outer)
                }
            }

            refreshMountedRoot()
            // An overlay that was already open had no window to show over.
            refreshOverlays()
        }
    }

    private val gestureClock = android.os.Handler(android.os.Looper.getMainLooper())
    private val gestureTick = Runnable { onGestureTick() }
    private var routing = false

    private fun routePointer(
        view: ExactGroup,
        event: android.view.MotionEvent,
    ): Boolean {
        if (routing || handle == 0L) return view.pass(event)
        routing = true
        try {
            val packed = forwardPointers(view, event)
            armDeadline(packed ushr 8)
            if (event.actionMasked == android.view.MotionEvent.ACTION_CANCEL) {
                return view.pass(event)
            }
            return when ((packed and 0xff).toInt()) {
                2 -> {
                    val cancel = android.view.MotionEvent.obtain(event)
                    cancel.action = android.view.MotionEvent.ACTION_CANCEL
                    view.pass(cancel)
                    cancel.recycle()
                    true
                }

                1 -> {
                    view.pass(event)
                    true
                }

                else -> {
                    view.pass(event)
                }
            }
        } finally {
            routing = false
        }
    }

    private fun forwardPointers(
        view: ExactGroup,
        event: android.view.MotionEvent,
    ): Long {
        val phase =
            when (event.actionMasked) {
                android.view.MotionEvent.ACTION_DOWN, android.view.MotionEvent.ACTION_POINTER_DOWN -> 0
                android.view.MotionEvent.ACTION_MOVE -> 1
                android.view.MotionEvent.ACTION_UP, android.view.MotionEvent.ACTION_POINTER_UP -> 2
                else -> 3
            }
        if (phase == 1) {
            var packed = 0L
            for (index in 0 until event.pointerCount) {
                packed = combinePointer(packed, sendPointer(view, event, index, phase))
            }
            return packed
        }
        return sendPointer(view, event, event.actionIndex, phase)
    }

    private fun sendPointer(
        view: ExactGroup,
        event: android.view.MotionEvent,
        index: Int,
        phase: Int,
    ): Long {
        val kind =
            when (event.getToolType(index)) {
                android.view.MotionEvent.TOOL_TYPE_MOUSE -> 1
                android.view.MotionEvent.TOOL_TYPE_STYLUS -> 2
                else -> 0
            }
        val x = (view.left + event.getX(index)) / density
        val y = (view.top + event.getY(index)) / density
        return nativePointer(handle, event.getPointerId(index).toLong(), phase, x, y, event.eventTime, kind)
    }

    private fun combinePointer(
        left: Long,
        right: Long,
    ): Long {
        val route = max(left and 0xff, right and 0xff)
        val leftWait = left ushr 8
        val rightWait = right ushr 8
        val wait =
            when {
                leftWait == 0L -> rightWait
                rightWait == 0L -> leftWait
                else -> min(leftWait, rightWait)
            }
        return route or (wait shl 8)
    }

    private fun armDeadline(wait: Long) {
        gestureClock.removeCallbacks(gestureTick)
        if (wait > 0) gestureClock.postDelayed(gestureTick, wait)
    }

    private fun onGestureTick() {
        if (handle == 0L || routing) return
        val packed = nativeGestureAdvance(handle, android.os.SystemClock.uptimeMillis())
        if ((packed and 0xff) == 2L) {
            val root = mountedRoot?.view ?: return
            val now = android.os.SystemClock.uptimeMillis()
            val cancel = android.view.MotionEvent.obtain(now, now, android.view.MotionEvent.ACTION_CANCEL, 0f, 0f, 0)
            routing = true
            try {
                root.pass(cancel)
            } finally {
                routing = false
            }
            cancel.recycle()
        }
        armDeadline(packed ushr 8)
    }

    private fun refreshMountedRoot() {
        val mounted = mountedRoot ?: return
        val node = nodes[mounted.id]

        if (node == null) {
            mounted.container.removeView(mounted.view)
            mountedRoot = null

            return
        }

        val frame = node.outer.frame
        val width = (frame.right.roundToInt() - frame.left.roundToInt()).coerceAtLeast(0)

        val height = (frame.bottom.roundToInt() - frame.top.roundToInt()).coerceAtLeast(0)
        val left = frame.left.roundToInt()
        val top = frame.top.roundToInt()
        val current = node.outer.layoutParams as? FrameLayout.LayoutParams
        if (current == null || current.width != width || current.height != height || current.leftMargin != left ||
            current.topMargin != top
        ) {
            node.outer.layoutParams =
                FrameLayout.LayoutParams(width, height, Gravity.TOP or Gravity.LEFT).apply {
                    leftMargin = left
                    topMargin = top
                }
        }
    }

    fun apply(encoded: String) {
        checkUiThread()
        suppress {
            val mutations = JSONArray(encoded)
            var relabel = false
            var focus: Long? = null
            repeat(mutations.length()) { index ->
                val mutation = mutations.getJSONObject(index)
                val name = mutation.keys().next()
                val fields = mutation.getJSONObject(name)
                val id = fields.optLong("id", -1)
                when (name) {
                    "Create" -> {
                        create(id, fields.getString("kind"), fields.getJSONObject("props"))
                        scrollToOffset(checkNotNull(nodes[id]))
                        relabel = relabel || labelledBy(fields.getJSONObject("props")) != null
                        if (!fields.getJSONObject("props").isNull("focus_request")) focus = id
                    }

                    "UpdateProps" -> {
                        val node = checkNotNull(nodes[id])
                        val scrolled = node.props.optJSONObject("scroll_offset")?.toString()
                        val hadText = fieldText(node.props) != null
                        node.props = fields.getJSONObject("props")
                        // The app took its text away, so the field starts empty.
                        if (hadText && fieldText(node.props) == null) (node.control as? EditText)?.setText("")
                        update(node)
                        if (node.props.optJSONObject("scroll_offset")?.toString() != scrolled) scrollToOffset(node)
                        relabel = relabel || labelledBy(node.props) != null
                        if (!node.props.isNull("focus_request")) focus = id
                    }

                    "UpdateLayout" -> {
                        val node = checkNotNull(nodes[id])
                        node.outer.frame =
                            RectF(
                                px(fields.getDouble("x")),
                                px(fields.getDouble("y")),
                                px(fields.getDouble("x") + fields.getDouble("width")),
                                px(fields.getDouble("y") + fields.getDouble("height")),
                            )
                        node.outer.requestLayout()
                        (node.outer.parent as? View)?.requestLayout()
                        resizeScroll(node)
                    }

                    "InsertChild" -> {
                        val parent = checkNotNull(nodes[fields.getLong("parent")])
                        val child = checkNotNull(nodes[fields.getLong("child")])
                        check(child.parent == null)
                        val position = fields.getInt("index")
                        parent.children.add(position, child.id)
                        child.parent = parent.id

                        // An overlay's view is in its own window, so the
                        // overlays before this child do not count towards
                        // where its view goes.
                        if (child.presented == null) {
                            val before = parent.children.take(position).count { nodes[it]?.presented == null }
                            parent.content.addView(
                                child.outer,
                                before + if (parent.content === parent.outer && parent.control != null) 1 else 0,
                            )
                        }

                        if (parent.kind == "pressable") decorative(child.outer)
                        resizeScroll(parent)
                    }

                    "RemoveChild" -> {
                        val parent = checkNotNull(nodes[fields.getLong("parent")])
                        val child = checkNotNull(nodes[fields.getLong("child")])
                        // An overlay comes down now that it has no parent to show over.
                        child.presented?.let(::hide) ?: parent.content.removeView(child.outer)
                        parent.children.remove(child.id)
                        child.parent = null
                        resizeScroll(parent)
                    }

                    "Delete" -> {
                        if (focus == id) focus = null
                        nodes.remove(id)?.let { node ->
                            node.presented?.let(::hide)
                            node.outer.clearFocus()
                            (node.outer.parent as? ViewGroup)?.removeView(node.outer)
                            stopAnimation(node)

                            if (node.kind == "rive") {
                                (node.control as? ImageView)?.setImageDrawable(null)
                                node.riveBitmap = null
                            }

                            node.outer.removeAllViews()
                        }
                    }

                    else -> {
                        error("Unknown native mutation $name")
                    }
                }
            }
            if (relabel) linkLabels()
            refresh()
            refreshMountedRoot()
            refreshOverlays()
            focus?.let { nodes[it] }?.let(::moveFocus)
            findNews()
        }
    }

    /** Finds out which live regions have news. */
    private fun findNews() {
        for (entry in regions) {
            val words = words(entry.key)
            val before = entry.setValue(words)

            if (before == null) {
                quiet += entry.key
            } else if (before != words) {
                quiet -= entry.key
            }
        }
    }

    /** What a view says: its name, or the texts in it. */
    private fun words(view: View): String {
        val name = view.contentDescription ?: (view as? TextView)?.text

        if (name != null) return name.toString()
        val parts = (view as? ViewGroup)?.let { group -> (0 until group.childCount).map { words(group.getChildAt(it)) } }

        return parts.orEmpty().filter(String::isNotBlank).joinToString(" ")
    }

    /**
     * Shows each open `Modal` and `Popover` and takes down each closed one,
     * once the views they hold are in place. An overlay needs a window: until
     * the tree it belongs to is attached to one, it stays down.
     */
    private fun refreshOverlays() {
        for (node in nodes.values.toList()) {
            val presented = node.presented ?: continue
            val overlay = node.props.optJSONObject("overlay")
            val open = overlay?.optBoolean("open") == true && node.parent != null && nodes.containsKey(node.id)
            val name = overlay?.string("initial_focus")
            val target = nodes.values.firstOrNull { open && name != null && it.props.string("id") == name }
            // The field above a list of suggestions, which is typed in while the list is open.
            val outside = target != null && generateSequence(target) { inner -> inner.parent?.let(nodes::get) }.none { it === node }
            val shown =
                if (node.kind == "modal") {
                    refreshDialog(node, presented, open)
                } else {
                    refreshPopup(node, presented, open, leaveFocus = outside)
                }

            if (shown && target != null && !(outside && target.outer.hasFocus())) moveFocus(target)
        }
    }

    /** Takes an overlay's window down without asking anyone. */
    private fun hide(presented: Presented) {
        presented.closing = true
        presented.dialog?.takeIf { it.isShowing }?.dismiss()
        presented.popup?.takeIf { it.isShowing }?.dismiss()
        presented.closing = false
    }

    /**
     * The view an overlay is placed against, and that view's node: the nearest
     * ancestor shown in a window of its own, or else the root of the tree.
     */
    private fun windowOf(node: Node): Node {
        var current = node

        while (true) {
            val parent = current.parent?.let(nodes::get) ?: return current

            if (parent.presented?.showing == true) return parent
            current = parent
        }
    }

    /**
     * Whether a touch beside a popover presses the control it hangs from. A popover that leaves input focus alone
     * lets the touch through to that control, which answers it itself.
     *
     * With TalkBack on, a double tap anywhere presses what its cursor is on, and Android says that the tap was at
     * 0, 0. The cursor tells what is pressed, which may be something in the popover too.
     */
    private fun isForAnchor(
        node: Node,
        presented: Presented,
        event: MotionEvent,
    ): Boolean {
        val name = node.props.optJSONObject("overlay")?.string("anchor") ?: return false
        val anchor = nodes.values.firstOrNull { it.props.string("id") == name }?.outer ?: return false
        val isExplored = context.getSystemService(AccessibilityManager::class.java)?.isTouchExplorationEnabled == true

        if (isExplored && (hasCursor(anchor) || hasCursor(presented.frame))) return true

        if (!anchor.isAttachedToWindow) return false
        val corner = IntArray(2).also(anchor::getLocationOnScreen)
        val x = event.rawX - corner[0]
        val y = event.rawY - corner[1]

        return x >= 0 && y >= 0 && x < anchor.width && y < anchor.height
    }

    /** Whether TalkBack's cursor is on a view or on something in it. */
    private fun hasCursor(view: View): Boolean =
        view.isAccessibilityFocused || (view is ViewGroup && (0 until view.childCount).any { hasCursor(view.getChildAt(it)) })

    /** The Activity this host draws in, which a dialog needs. */
    private fun activity(): Activity? =
        generateSequence(context) { (it as? ContextWrapper)?.baseContext }.filterIsInstance<Activity>().firstOrNull()

    /**
     * Shows or takes down a modal's dialog. Returns whether this call showed
     * it. The modal itself covers the viewport; the dialog is as large as what
     * the modal holds, and Android centres it and dims the screen behind it.
     */
    private fun refreshDialog(
        node: Node,
        presented: Presented,
        open: Boolean,
    ): Boolean {
        val held =
            node.children
                .mapNotNull(nodes::get)
                .filter { it.presented == null && !it.props.optBoolean("hidden") }
                .map { it.outer.frame }
        val bounds = RectF()
        held.forEach(bounds::union)
        val width = bounds.width().roundToInt()
        val height = bounds.height().roundToInt()
        val activity = activity()

        if (!open || activity == null || width <= 0 || height <= 0 || !windowOf(node).outer.isAttachedToWindow) {
            hide(presented)

            return false
        }
        val modal = node.outer.frame
        node.outer.layoutParams =
            FrameLayout.LayoutParams(modal.width().roundToInt(), modal.height().roundToInt(), Gravity.TOP or Gravity.LEFT).apply {
                leftMargin = -bounds.left.roundToInt()
                topMargin = -bounds.top.roundToInt()
            }
        val dialog =
            presented.dialog ?: ModalDialog(activity) { emit(node.id, DISMISS) }.also {
                it.setContentView(presented.frame, ViewGroup.LayoutParams(width, height))
                presented.dialog = it
            }
        presented.frame.layoutParams =
            presented.frame.layoutParams.apply {
                this.width = width
                this.height = height
            }
        dialog.window?.setLayout(width, height)

        if (dialog.isShowing) return false
        dialog.show()

        return true
    }

    /**
     * Shows or takes down a popover's popup window. Returns whether this call
     * showed it. Layout has already placed the popover beside its anchor, in
     * viewport coordinates, so the window goes exactly there. With [leaveFocus]
     * it opens without taking input focus.
     */
    private fun refreshPopup(
        node: Node,
        presented: Presented,
        open: Boolean,
        leaveFocus: Boolean,
    ): Boolean {
        val frame = node.outer.frame
        val width = frame.width().roundToInt()
        val height = frame.height().roundToInt()
        val below = windowOf(node)

        if (!open || width <= 0 || height <= 0 || !below.outer.isAttachedToWindow) {
            hide(presented)

            return false
        }
        node.outer.layoutParams = FrameLayout.LayoutParams(width, height)
        val popup =
            presented.popup ?: PopupWindow(presented.frame, width, height, true).also { popup ->
                popup.setBackgroundDrawable(null)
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

                    if (outside && !(beside && isForAnchor(node, presented, event))) emit(node.id, DISMISS)
                    outside
                }
                // Back closes a popup window itself. That is reported as a
                // request, and the popup shows again if the app keeps it open.
                popup.setOnDismissListener {
                    if (!presented.closing && !closed) {
                        emit(node.id, DISMISS)
                        suppress { refreshOverlays() }
                    }
                }
                presented.popup = popup
            }
        // The viewport's origin in the window the popup is placed against.
        val origin = IntArray(2)
        below.outer.getLocationInWindow(origin)
        val viewport = below.outer.frame
        val left = origin[0] - viewport.left.roundToInt() + frame.left.roundToInt()
        val top = origin[1] - viewport.top.roundToInt() + frame.top.roundToInt()

        if (popup.isShowing) {
            popup.update(left, top, width, height)

            return false
        }
        popup.isFocusable = !leaveFocus
        // Below the on-screen keyboard, whose touches would else count as outside the popup.
        popup.inputMethodMode = if (leaveFocus) PopupWindow.INPUT_METHOD_NEEDED else PopupWindow.INPUT_METHOD_FROM_FOCUSABLE
        popup.showAtLocation(below.outer, Gravity.NO_GRAVITY, left, top)

        return true
    }

    /**
     * Carries out a one-shot focus request. The surface sends `focus_request`
     * only with the commit that makes the request, so focus moves once.
     *
     * A text field takes input focus. Other views take it only outside touch
     * mode, as with a keyboard, a braille display or a remote, so TalkBack's
     * cursor is moved to them as well.
     */
    private fun moveFocus(node: Node) {
        val view = node.control ?: node.outer

        if (!view.requestFocus()) holdFocus(view)
        view.performAccessibilityAction(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS, null)
    }

    /**
     * Gives input focus to a view that nobody can press, such as the heading of
     * a new screen, until the person moves on. Outside touch mode something
     * always has it: with the last screen gone Android would pick a control, and
     * TalkBack would leave the heading for it. The next Tab goes on from here.
     */
    private fun holdFocus(view: View) {
        if (view.isInTouchMode || view.isFocusable) return
        val highlight = view.defaultFocusHighlightEnabled
        view.isFocusable = true
        view.defaultFocusHighlightEnabled = false
        view.setOnFocusChangeListener { _, focused ->
            if (!focused) {
                view.onFocusChangeListener = null
                view.isFocusable = false
                view.defaultFocusHighlightEnabled = highlight
            }
        }
        view.requestFocus()
    }

    /**
     * Tells accessibility services which field each label names: a text
     * field, toggle or slider that one `Text` names through `aria_labelled_by`
     * is that text's `labelFor` target, as `<label for>` is on the web.
     */
    private fun linkLabels() {
        val named = nodes.values.mapNotNull { node -> node.props.string("id")?.let { it to node } }.toMap()

        for (field in nodes.values) {
            val control = field.control ?: continue
            val ids = labelledBy(field.props) ?: continue

            if (ids.length() != 1 || !(control is EditText || control is CompoundButton || control is SeekBar)) continue
            val label = named[ids.getString(0)]?.takeIf { it.kind == "text" }?.control ?: continue

            if (control.id == View.NO_ID) control.id = View.generateViewId()
            label.labelFor = control.id
        }
    }

    /** The ids naming a node. They travel inside the props' nested `aria` object. */
    private fun labelledBy(props: JSONObject): JSONArray? = props.optJSONObject("aria")?.optJSONArray("aria_labelled_by")

    fun setDarkMode(value: Boolean) {
        checkUiThread()
        dark = value
        suppress {
            nodes.values.forEach(::update)
            refresh()
        }
    }

    /** Activity lifecycle owner must forward onStart/onStop. */
    fun setForeground(value: Boolean) {
        checkUiThread()

        if (!value && foreground) {
            suspendedFocus = nodes.values.firstOrNull { it.control?.isFocused == true || it.outer.isFocused }?.id
        }

        foreground = value
        suppress {
            refresh()

            if (value) {
                suspendedFocus?.let { id -> nodes[id]?.let { (it.control ?: it.outer).requestFocus() } }
                suspendedFocus = null
            }
        }
    }

    override fun close() {
        if (closed) return
        checkUiThread()
        suppress {
            nodes.values.forEach { node ->
                node.presented?.let(::hide)
                stopAnimation(node)
                node.outer.clearFocus()
                (node.outer.parent as? ViewGroup)?.removeView(node.outer)
                node.outer.removeAllViews()
            }
            nodes.clear()
            mountedRoot = null
            suspendedFocus = null
            handle = 0L
            closed = true
        }
    }

    private inline fun suppress(operation: () -> Unit) {
        applying++
        try {
            operation()
        } finally {
            applying--
        }
    }

    private fun px(value: Double): Float = (value * density).toFloat()

    /** Every line's height in points, or null for the font's own. */
    private fun lineHeight(props: JSONObject): Double? {
        val height = props.optJSONObject("line_height") ?: return null
        val points =
            when {
                height.has("relative") -> height.getDouble("relative") * props.number("font_size", 14.0)
                height.has("fixed") -> height.getDouble("fixed")
                else -> return null
            }

        return points.takeIf { it.isFinite() && it > 0 }
    }

    /**
     * Border stroke widths in device pixels: per-edge `border_widths` when set,
     * otherwise the uniform `border_width` on every side.
     */
    private fun borderEdges(props: JSONObject): FloatArray {
        val edges = props.optJSONObject("border_widths")

        return if (edges != null) {
            floatArrayOf(
                px(edges.number("top")),
                px(edges.number("right")),
                px(edges.number("bottom")),
                px(edges.number("left")),
            )
        } else {
            val width = px(props.number("border_width"))
            floatArrayOf(width, width, width, width)
        }
    }

    private fun create(
        id: Long,
        kind: String,
        props: JSONObject,
    ) {
        check(!nodes.containsKey(id))
        val context = ContextThemeWrapper(this.context, if (dark) android.R.style.Theme_Material else android.R.style.Theme_Material_Light)
        val outer = if (kind == "pressable") PressableGroup(context) else ExactGroup(context)
        var scroll: ScrollParts? = null
        var content = outer
        val control: View? =
            when (kind) {
                "view", "form", "hidden_input", "select", "file_input", "color_picker" -> {
                    null
                }

                "text", "text_run", "rich_text" -> {
                    Label(context).apply {
                        TextLayout.apply(this)
                        gravity = Gravity.TOP or Gravity.START
                    }
                }

                "button" -> {
                    PressButton(context).apply {
                        TextLayout.apply(this)
                        isAllCaps = false
                        setPadding(0, 0, 0, 0)
                        minWidth = 0
                        minHeight = 0
                        minimumWidth = 0
                        minimumHeight =
                            0
                    }
                }

                "text_input", "password_input", "number_input" -> {
                    EditText(context).apply {
                        setSingleLine(true)
                        inputType =
                            InputType.TYPE_CLASS_TEXT or

                            if (kind == "password_input") {
                                InputType.TYPE_TEXT_VARIATION_PASSWORD or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                            } else {
                                InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                            }

                        imeOptions = EditorInfo.IME_ACTION_DONE
                        setPadding(0, 0, 0, 0)
                        includeFontPadding = false
                    }
                }

                // Several lines of text: Enter adds a line, the text wraps, and
                // the field scrolls its own content.
                "text_area" -> {
                    EditText(context).apply {
                        setSingleLine(false)
                        inputType =
                            InputType.TYPE_CLASS_TEXT or
                            InputType.TYPE_TEXT_FLAG_MULTI_LINE or
                            InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                        imeOptions = EditorInfo.IME_FLAG_NO_ENTER_ACTION
                        setHorizontallyScrolling(false)
                        isVerticalScrollBarEnabled = true
                        setPadding(0, 0, 0, 0)
                        includeFontPadding = false
                    }
                }

                "switch" -> {
                    Switch(context)
                }

                "checkbox" -> {
                    HalfCheckBox(context)
                }

                "radio" -> {
                    RadioButton(context)
                }

                "slider" -> {
                    object : SeekBar(context) {
                        override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
                            super.onInitializeAccessibilityNodeInfo(info)
                            nodes[id]?.props?.optJSONObject("slider")?.let { info.text = it.getDouble("value").toString() }
                        }

                        override fun performAccessibilityAction(
                            action: Int,
                            arguments: android.os.Bundle?,
                        ): Boolean {
                            if (action == AccessibilityNodeInfo.ACTION_SCROLL_FORWARD ||
                                action == AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD
                            ) {
                                if (!isEnabled) return false

                                emit(id, if (action == AccessibilityNodeInfo.ACTION_SCROLL_FORWARD) 8 else 9)

                                return true
                            }

                            return super.performAccessibilityAction(action, arguments)
                        }

                        override fun onKeyDown(
                            code: Int,
                            event: KeyEvent,
                        ): Boolean {
                            val rtl = layoutDirection == View.LAYOUT_DIRECTION_RTL
                            val forward = if (rtl) KeyEvent.KEYCODE_DPAD_LEFT else KeyEvent.KEYCODE_DPAD_RIGHT
                            val backward = if (rtl) KeyEvent.KEYCODE_DPAD_RIGHT else KeyEvent.KEYCODE_DPAD_LEFT
                            val increase = code == forward || code == KeyEvent.KEYCODE_DPAD_UP
                            val decrease = code == backward || code == KeyEvent.KEYCODE_DPAD_DOWN

                            if (increase || decrease) {
                                if (event.repeatCount == 0) emit(id, if (increase) 8 else 9)

                                return true
                            }

                            return super.onKeyDown(code, event)
                        }
                    }.apply {
                        max = SLIDER_STEPS
                        setPadding(0, 0, 0, 0)
                    }
                }

                "linear_progress_indicator" -> {
                    ProgressBar(context, null, android.R.attr.progressBarStyleHorizontal).apply { max = SLIDER_STEPS }
                }

                "activity_indicator" -> {
                    ProgressBar(context)
                }

                "image", "rive" -> {
                    ImageView(context).apply { scaleType = ImageView.ScaleType.FIT_CENTER }
                }

                "scroll_view" -> {
                    val horizontal = GatedHorizontalScrollView(context).apply { isFillViewport = true }
                    val vertical = GatedScrollView(context).apply { isFillViewport = true }
                    content = ExactGroup(context)
                    vertical.addView(content)
                    horizontal.addView(vertical)
                    scroll = ScrollParts(horizontal, vertical)
                    horizontal.setOnScrollChangeListener { _, x, _, _, _ -> scrollEvent(id, x, vertical.scrollY) }
                    vertical.setOnScrollChangeListener { _, _, y, _, _ -> scrollEvent(id, horizontal.scrollX, y) }
                    horizontal
                }

                "pressable" -> {
                    null
                }

                "vector" -> {
                    VectorView(context, density)
                }

                else -> {
                    // Same as a plain view: an empty container. A custom kind
                    // used to stop the host, which closed the app.
                    null
                }
            }
        val node = Node(id, kind, outer, control, content, props, scroll)
        nodes[id] = node

        if (kind == "modal" || kind == "popover") {
            node.presented = Presented(FrameLayout(context).apply { addView(outer) })
        }

        if (control is EditText) node.keyListener = control.keyListener

        if (control != null) {
            outer.fill = control
            outer.addView(control)

            control.setOnFocusChangeListener { _, focused -> emit(id, if (focused) 3 else 4) }
        }

        when (control) {
            is EditText -> {
                control.addTextChangedListener(
                    object : TextWatcher {
                        override fun beforeTextChanged(
                            text: CharSequence?,
                            start: Int,
                            count: Int,
                            after: Int,
                        ) = Unit

                        override fun onTextChanged(
                            text: CharSequence?,
                            start: Int,
                            before: Int,
                            count: Int,
                        ) = Unit

                        override fun afterTextChanged(text: Editable?) {
                            emit(id, 1, text = text.toString())
                        }
                    },
                )
                control.setOnEditorActionListener { _, action, event ->
                    // A text area keeps Enter for a new line and never submits.
                    if (kind == "text_area") {
                        false
                    } else if (event?.action == KeyEvent.ACTION_DOWN) {
                        // From Android 15 on, a key comes with the field's own action, as it goes down and as it
                        // comes up.
                        true
                    } else if (action in
                        listOf(
                            EditorInfo.IME_ACTION_DONE,
                            EditorInfo.IME_ACTION_GO,
                            EditorInfo.IME_ACTION_NEXT,
                            EditorInfo.IME_ACTION_SEARCH,
                            EditorInfo.IME_ACTION_SEND,
                        ) || (event?.keyCode == KeyEvent.KEYCODE_ENTER && event.action == KeyEvent.ACTION_UP)
                    ) {
                        emit(id, 2, text = control.text.toString())
                        true
                    } else {
                        false
                    }
                }
            }

            is CompoundButton -> {
                control.setOnCheckedChangeListener { _, checked ->

                    if (kind == "radio") {
                        if (checked) emit(id, 5, 1.0)
                    } else {
                        // A half-ticked box shows nothing of its own state,
                        // which a press changes.
                        val mixed = (control as? HalfCheckBox)?.mixed == true
                        val proposed = if (mixed) nodes[id]?.props?.optBoolean("checked") != true else checked
                        emit(id, 5, if (proposed) 1.0 else 0.0)
                    }
                }

                if (kind == "radio") {
                    control.setOnKeyListener { _, code, event ->

                        if (code in RADIO_KEYS && event.action == KeyEvent.ACTION_DOWN) {
                            if (event.repeatCount ==
                                0
                            ) {
                                moveRadio(id, code == KeyEvent.KEYCODE_DPAD_RIGHT || code == KeyEvent.KEYCODE_DPAD_DOWN)
                            }
                            true
                        } else {
                            false
                        }
                    }
                }
            }

            is SeekBar -> {
                control.setOnSeekBarChangeListener(
                    object : SeekBar.OnSeekBarChangeListener {
                        override fun onProgressChanged(
                            bar: SeekBar,
                            position: Int,
                            fromUser: Boolean,
                        ) {
                            if (fromUser) emit(id, 6, position.toDouble() / SLIDER_STEPS)
                        }

                        override fun onStartTrackingTouch(bar: SeekBar) = Unit

                        override fun onStopTrackingTouch(bar: SeekBar) = Unit
                    },
                )
            }

            is PressButton -> {
                control.setOnClickListener { emit(id, 0) }
                control.onPressedChanged = { pressed -> emit(id, if (pressed) 10 else 11) }
            }
        }

        if (outer is PressableGroup) {
            outer.setOnClickListener { emit(id, 0) }
            outer.onPressedChanged = { pressed -> emit(id, if (pressed) 10 else 11) }

            outer.setOnFocusChangeListener { _, focused -> emit(id, if (focused) 3 else 4) }
        }

        update(node)
    }

    /** Maps the shared ARIA properties onto Android's accessibility APIs. */
    private fun applyAccessibility(
        target: View,
        props: JSONObject,
    ) {
        // The properties travel together, inside one nested object.
        val aria = props.optJSONObject("aria") ?: JSONObject()
        val label = props.string("accessibility_label")
        val role = aria.string("role")
        val ignored = role == "none" || role == "presentation"
        // Left to choose, Android before 16 drops a view that only the app
        // calls a heading or a list. Its own texts and pictures say so
        // themselves.
        target.importantForAccessibility =
            when {
                aria.optBoolean("aria_hidden") -> View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
                ignored && target is ImageView -> View.IMPORTANT_FOR_ACCESSIBILITY_NO
                target is TextView || target is ImageView -> View.IMPORTANT_FOR_ACCESSIBILITY_YES
                label != null || (role != null && !ignored) -> View.IMPORTANT_FOR_ACCESSIBILITY_YES
                else -> View.IMPORTANT_FOR_ACCESSIBILITY_AUTO
            }
        // One stop instead of a stop for each part.
        if (Build.VERSION.SDK_INT >= 28) {
            target.isScreenReaderFocusable = (label != null && role in READ_AS_ONE) || role in ITEMS
        }

        when (aria.string("aria_live")) {
            "polite" -> target.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE)
            "assertive" -> target.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_ASSERTIVE)
            else -> target.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_NONE)
        }

        val heading = role == "heading"
        val described = aria.string("aria_description")
        val valueText = aria.string("aria_value_text")
        val checked = if (target is HalfCheckBox && props.mixed()) "mixed" else aria.string("aria_checked")
        val mixedLabel = props.optJSONObject("extra")?.optJSONObject("mixed_label")?.string("Str")
        val pressed = aria.string("aria_pressed")
        // The current page or step reads as the selected one.
        val current = aria.string("aria_current")?.let { it != "false" } ?: false
        val selected = aria.optBoolean("aria_selected") || current
        val roleDescription =
            aria.string("aria_role_description")
                ?: props.optJSONObject("extra")?.optJSONObject("role_label")?.string("Str")
                ?: ROLE_WORDS[role]
        val expanded = if (aria.isNull("aria_expanded")) null else aria.optBoolean("aria_expanded")
        val position = aria.number("aria_pos_in_set", -1.0).toInt()

        val setSize = aria.number("aria_set_size", -1.0).toInt()
        if (role == null) roles.remove(target) else roles[target] = role
        if (setSize <= 0) setSizes.remove(target) else setSizes[target] = setSize
        // A container whose name goes with what is inside it, rather than
        // standing for it.
        val group = label != null && target is ViewGroup && !target.isClickable && role !in READ_AS_ONE
        val named = group || (label != null && target is EditText)
        // TalkBack may leave out what a view has to say for half a minute after it
        // last spoke, unless the view asks for more: the news in it does.
        val live = target.accessibilityLiveRegion != View.ACCESSIBILITY_LIVE_REGION_NONE

        if (!live) {
            regions.remove(target)
        } else if (target !in regions) {
            regions[target] = null
        }
        if (!live && !named && role == null && described == null && valueText == null && checked == null && !selected &&
            pressed == null && roleDescription == null && expanded == null && position <= 0 && setSize <= 0
        ) {
            target.accessibilityDelegate = null
            return
        }

        target.accessibilityDelegate =
            object : View.AccessibilityDelegate() {
                override fun onInitializeAccessibilityNodeInfo(
                    host: View,
                    info: AccessibilityNodeInfo,
                ) {
                    super.onInitializeAccessibilityNodeInfo(host, info)
                    if (live || host.isClickable) sayEveryChange(info)

                    if (host in quiet && host.accessibilityLiveRegion == View.ACCESSIBILITY_LIVE_REGION_POLITE) {
                        info.liveRegion = View.ACCESSIBILITY_LIVE_REGION_NONE
                    }

                    if (host is EditText && label != null) {
                        // TalkBack reads what a field holds and then its hint,
                        // and never its content description.
                        info.contentDescription = null
                        info.hintText = label

                        if (host.text.isEmpty()) {
                            info.text = listOfNotNull(label, host.hint).distinct().joinToString(", ")
                            info.isShowingHintText = true
                        }
                    } else if (group && !live && holdsParts(host as ViewGroup)) {
                        // A view that has a content description is read as that
                        // alone, whatever is inside. The name of a live region
                        // is its news.
                        info.contentDescription = null

                        if (Build.VERSION.SDK_INT >= 34 && role !in CELLS) info.containerTitle = label
                    }
                    // TalkBack announces the class name as the control's
                    // kind; the shared resolver already folded labels and
                    // relationships into contentDescription.
                    when (role) {
                        "button", "menuitem", "option", "tab", "treeitem" -> {
                            info.className = "android.widget.Button"
                        }

                        "checkbox", "menuitemcheckbox" -> {
                            info.className = "android.widget.CheckBox"
                        }

                        "radio", "menuitemradio" -> {
                            info.className = "android.widget.RadioButton"
                        }

                        "switch" -> {
                            info.className = "android.widget.Switch"
                        }

                        "img" -> {
                            info.className = "android.widget.ImageView"
                        }

                        "slider" -> {
                            info.className = "android.widget.SeekBar"
                        }

                        "progressbar", "meter" -> {
                            info.className = "android.widget.ProgressBar"
                        }

                        "textbox", "searchbox" -> {
                            info.className = "android.widget.EditText"
                        }

                        "link" -> {
                            info.className = "android.widget.TextView"
                        }

                        "combobox" -> {
                            info.className = "android.widget.Spinner"
                        }

                        // What Material's tabs say they are. TalkBack doesn't
                        // count the tabs of a `TabWidget`.
                        "tablist" -> {
                            info.className = "android.widget.HorizontalScrollView"
                        }
                    }

                    if (heading && Build.VERSION.SDK_INT >= 28) info.isHeading = true
                    // A field's hint is its placeholder, so a description goes
                    // beside it.
                    described?.let { if (Build.VERSION.SDK_INT >= 28) info.tooltipText = it else info.hintText = it }

                    if (valueText != null && Build.VERSION.SDK_INT >= 30) {
                        info.stateDescription = valueText
                    }
                    // A toggle button is on or off, where a button is only pressed.
                    if (pressed != null) info.className = "android.widget.ToggleButton"
                    roleDescription?.let { info.extras.putCharSequence("AccessibilityNodeInfo.roleDescription", it) }

                    when (checked ?: pressed) {
                        "true" -> {
                            info.isCheckable = true
                            info.isChecked = true

                            if (Build.VERSION.SDK_INT >= 30 && valueText == null && info.className in TOGGLES) {
                                info.stateDescription = ToggleButton(host.context).textOn
                            }
                        }

                        "false" -> {
                            info.isCheckable = true
                            info.isChecked = false

                            if (Build.VERSION.SDK_INT >= 30 && valueText == null && info.className in TOGGLES) {
                                info.stateDescription = ToggleButton(host.context).textOff
                            }
                        }

                        // TalkBack would call this state "not checked", so the
                        // app has a word for it.
                        "mixed" -> {
                            info.isCheckable = true
                            info.isChecked = false

                            if (Build.VERSION.SDK_INT >= 30 && valueText == null) info.stateDescription = mixedLabel
                        }
                    }

                    if (selected) info.isSelected = true
                    // TalkBack tells the state from what is left to do: it calls
                    // a view that can be expanded collapsed.
                    expanded?.let {
                        info.addAction(
                            if (it) {
                                AccessibilityNodeInfo.AccessibilityAction.ACTION_COLLAPSE
                            } else {
                                AccessibilityNodeInfo.AccessibilityAction.ACTION_EXPAND
                            },
                        )
                    }

                    count(host, info, position, setSize)
                }

                override fun performAccessibilityAction(
                    host: View,
                    action: Int,
                    args: Bundle?,
                ): Boolean {
                    // Opening and closing is what pressing the control does.
                    if (expanded != null &&
                        (action == AccessibilityNodeInfo.ACTION_EXPAND || action == AccessibilityNodeInfo.ACTION_COLLAPSE)
                    ) {
                        return host.isEnabled && host.performClick()
                    }

                    return super.performAccessibilityAction(host, action, args)
                }
            }
    }

    /** Says how many items or cells there are, and which of them this is. */
    private fun count(
        host: View,
        info: AccessibilityNodeInfo,
        position: Int,
        setSize: Int,
    ) {
        val role = roles[host]

        if (role in TABLES) {
            val rows = inside(host, ROW).map { inside(it, CELLS).size }
            info.collectionInfo = AccessibilityNodeInfo.CollectionInfo.obtain(rows.size, rows.maxOrNull() ?: 0, false)
        } else if (role in LISTS) {
            val across = role == "tablist"
            val items = inside(host, LISTED)
            val size = items.firstNotNullOfOrNull(setSizes::get) ?: items.size
            info.collectionInfo =
                AccessibilityNodeInfo.CollectionInfo.obtain(if (across) 1 else size, if (across) size else 1, false)
        }

        if (role in CELLS) {
            val row = around(host, ROW) ?: return
            val table = around(row, TABLES) ?: return
            info.place(inside(table, ROW).indexOf(row), inside(row, CELLS).indexOf(host), role in HEADERS)
        } else {
            val list = if (role in LISTED) around(host, LISTS) else null

            if (list == null && (position <= 0 || setSize <= 0)) return
            val index = if (position > 0) position - 1 else inside(checkNotNull(list), LISTED).indexOf(host)

            if (roles[list] == "tablist") info.place(0, index, false) else info.place(index, 0, false)
        }
    }

    private fun AccessibilityNodeInfo.place(
        row: Int,
        column: Int,
        heading: Boolean,
    ) {
        collectionItemInfo = AccessibilityNodeInfo.CollectionItemInfo.obtain(row, 1, column, 1, heading, isSelected)
    }

    /** The views inside [view] with one of [wanted] roles, without those inside one of them, in order. */
    private fun inside(
        view: View,
        wanted: Set<String>,
    ): List<View> {
        val group = view as? ViewGroup ?: return emptyList()

        return (0 until group.childCount).map(group::getChildAt).flatMap { child ->
            if (roles[child] in wanted) listOf(child) else inside(child, wanted)
        }
    }

    /** The nearest view around [view] with one of [wanted] roles. */
    private fun around(
        view: View,
        wanted: Set<String>,
    ): View? = generateSequence(view.parent as? View) { it.parent as? View }.firstOrNull { roles[it] in wanted }

    private fun holdsParts(group: ViewGroup): Boolean =
        (0 until group.childCount).map(group::getChildAt).any { child ->
            child.visibility == View.VISIBLE &&
                child.importantForAccessibility != View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS &&
                (child.isImportantForAccessibility || (child is ViewGroup && holdsParts(child)))
        }

    private fun update(node: Node) {
        val props = node.props
        val outer = node.outer
        val rtl = props.string("direction") == "Rtl"
        outer.layoutDirection = if (rtl) View.LAYOUT_DIRECTION_RTL else View.LAYOUT_DIRECTION_LTR
        outer.visibility = if (props.optBoolean("hidden")) View.GONE else View.VISIBLE
        outer.alpha = props.number("opacity", 1.0).toFloat()
        outer.radius = px(props.number("corner_radius"))
        outer.clipping = props.optBoolean("clip") || outer.radius > 0f

        val borderEdges = borderEdges(props)
        // A dialog dims the screen behind it, so the backdrop a modal draws on
        // the web has nothing to cover here.
        val background = if (node.kind == "modal") null else "background"
        outer.background =
            SurfaceDrawable(
                background?.let { props.color(it, android.graphics.Color.TRANSPARENT) } ?: android.graphics.Color.TRANSPARENT,
                props.color("border_color", android.graphics.Color.TRANSPARENT),
                borderEdges,
                outer.radius,
            )
        val control = node.control
        control?.layoutDirection = outer.layoutDirection
        val label = props.string("accessibility_label")
        val target = control ?: outer
        target.contentDescription = label

        applyAccessibility(target, props)
        // A labelled drawing is an image; an unlabelled one is decoration.
        if (control is VectorView && props.optJSONObject("aria")?.optBoolean("aria_hidden") != true) {
            control.importantForAccessibility =
                if (label != null) View.IMPORTANT_FOR_ACCESSIBILITY_YES else View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        val foregroundColor = props.color("color", if (dark) 0xffeeeeee.toInt() else 0xff202124.toInt())

        if (control is Button || control is EditText) {
            val sharedPaint =
                !props.isNull("background") ||
                    !props.isNull("border_width") ||
                    !props.isNull("border_widths") ||
                    !props.isNull("border_color") ||
                    outer.radius > 0f
            control.background = if (sharedPaint) null else node.nativeBackground

            if (!sharedPaint) {
                // The app's own text color goes with its page, whatever the theme is, so the fill suits the text:
                // of the two below, the one it stands out from more.
                val onDark =
                    if (props.isNull("color")) dark else android.graphics.Color.luminance(foregroundColor) > 0.24f
                control.backgroundTintList =
                    ColorStateList.valueOf(
                        if (control is EditText) {
                            foregroundColor
                        } else if (onDark) {
                            0xff424242.toInt()
                        } else {
                            0xffe0e0e0.toInt()
                        },
                    )
            }

            control.setPadding(0, 0, 0, 0)
        }

        if (control is TextView) {
            control.textDirection = if (rtl) View.TEXT_DIRECTION_RTL else View.TEXT_DIRECTION_LTR
            // Android draws the nearest weight the system font has.
            val weight =
                when (props.string("font_weight")) {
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

            val italic = props.optBoolean("italic")
            control.typeface = Typeface.create(Typeface.DEFAULT, weight, italic)
            control.setTextSize(TypedValue.COMPLEX_UNIT_PX, px(props.number("font_size", 14.0)))
            control.setTextColor(foregroundColor)
            control.gravity =

                (if ((control is EditText && node.kind != "text_area") || control is Button) Gravity.CENTER_VERTICAL else Gravity.TOP) or
                when (props.string("text_align")) {
                    "center" -> Gravity.CENTER_HORIZONTAL
                    "end" -> Gravity.END
                    "start" -> Gravity.START
                    else -> if (node.kind == "button") Gravity.CENTER_HORIZONTAL else Gravity.START
                }

            if (control is EditText) {
                // A field without a text belongs to the person typing in it.
                val value = fieldText(props)
                if (value != null && control.text.toString() != value) {
                    // The cursor of a field being typed in stays before the same text
                    // as it was, or as far along as the new text reaches.
                    val cursor = control.selectionEnd.coerceAtLeast(0)
                    val after = control.text.substring(cursor)
                    val typing = control.isFocused && value.endsWith(after)
                    control.setText(value)
                    control.setSelection(if (typing) value.length - after.length else cursor.coerceAtMost(value.length))
                }

                control.hint = props.string("placeholder")

                autofill(control, node.kind, props.string("autocomplete"))

                // Keyboard shape, capitalization, correction and the return-key
                // name follow the typed props. A password field keeps its own
                // masking and correction behavior.
                val secure = node.kind == "password_input"
                val area = node.kind == "text_area"
                if (!secure) {
                    val keyboard = props.string("keyboard") ?: "text"
                    val capitalize = props.string("capitalize") ?: "none"
                    val autocorrect = props.isNull("autocorrect") || props.optBoolean("autocorrect", true)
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
                    if (area && inputType and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_TEXT) {
                        inputType = inputType or InputType.TYPE_TEXT_FLAG_MULTI_LINE
                    }
                    if (control.inputType != inputType) control.inputType = inputType
                }

                // A read-only field refuses edits but stays selectable.
                if (props.optBoolean("read_only")) {
                    control.keyListener = null
                } else if (control.keyListener == null) {
                    control.keyListener = node.keyListener
                }

                // The longest value the field accepts, the way HTML's
                // `maxlength` behaves.
                val maxLength = if (props.isNull("max_length")) null else props.number("max_length", 0.0).toInt()
                if (maxLength == null) {
                    control.filters = emptyArray()
                } else if (control.filters
                        ?.filterIsInstance<InputFilter.LengthFilter>()
                        ?.firstOrNull()
                        ?.max != maxLength
                ) {
                    control.filters = arrayOf(InputFilter.LengthFilter(maxLength))
                }

                // What the return key is named. A text area's return key adds
                // a line, so it keeps the plain return key.
                val ime =
                    if (area) {
                        EditorInfo.IME_FLAG_NO_ENTER_ACTION
                    } else {
                        when (props.string("submit_label") ?: "done") {
                            "go" -> EditorInfo.IME_ACTION_GO
                            "next" -> EditorInfo.IME_ACTION_NEXT
                            "search" -> EditorInfo.IME_ACTION_SEARCH
                            "send" -> EditorInfo.IME_ACTION_SEND
                            else -> EditorInfo.IME_ACTION_DONE
                        }
                    }
                if (control.imeOptions != ime) control.imeOptions = ime

                control.setHintTextColor(if (dark) 0xffa0a0a0.toInt() else 0xff707070.toInt())
            } else if (control !is CompoundButton) {
                control.text = ExactLineHeightSpan.lined(props.string("text") ?: "", lineHeight(props)?.let(::px))
            }
        }
        when (control) {
            is CompoundButton -> {
                val accent = props.color("color", 0xff2563eb.toInt())
                val mixed = control is HalfCheckBox && props.mixed()
                (control as? HalfCheckBox)?.mixed = mixed
                control.isChecked = props.optBoolean("checked") && !mixed
                val tint =
                    ColorStateList(
                        arrayOf(intArrayOf(android.R.attr.state_checked), intArrayOf()),
                        intArrayOf(
                            accent,
                            if (mixed) {
                                accent
                            } else if (dark) {
                                0xffbbbbbb.toInt()
                            } else {
                                0xff616161.toInt()
                            },
                        ),
                    )

                if (control is Switch) {
                    control.thumbTintList = tint
                    control.trackTintList = tint
                } else {
                    control.buttonTintList = tint
                }
            }

            is SeekBar -> {
                val slider = props.optJSONObject("slider")
                if (slider !=
                    null
                ) {
                    control.progress =
                        (
                            ((slider.getDouble("value") - slider.getDouble("min")) / (slider.getDouble("max") - slider.getDouble("min"))) *
                                SLIDER_STEPS
                        ).roundToInt().coerceIn(0, SLIDER_STEPS)

                    if (android.os.Build.VERSION.SDK_INT >= 30) control.stateDescription = slider.getDouble("value").toString()
                }
                control.progressTintList = ColorStateList.valueOf(props.color("color", 0xff2563eb.toInt()))
                control.thumbTintList = control.progressTintList

                control.progressBackgroundTintList = ColorStateList.valueOf(if (dark) 0xffbbbbbb.toInt() else 0xff616161.toInt())
            }

            is ProgressBar -> {
                val progress = props.optJSONObject("progress")
                val fraction = progress?.optDouble("determinate", Double.NaN)
                control.isIndeterminate = node.kind == "activity_indicator" || fraction == null || fraction.isNaN()

                if (fraction != null && !fraction.isNaN()) control.progress = (fraction * SLIDER_STEPS).roundToInt()
                control.progressTintList = ColorStateList.valueOf(props.color("color", 0xff2563eb.toInt()))
                control.indeterminateTintList = control.progressTintList
            }

            is ImageView -> {
                val source = props.string("source")

                if (node.imageSource != source) {
                    node.imageSource = source
                    control.setImageDrawable(null)

                    if (source != null && source.startsWith(ASSET_SCHEME)) {
                        control.setImageBitmap(assetBitmap(source))
                    } else if (source != null) {
                        control.setImageURI(localImage(source))

                        if (control.drawable == null) {
                            unreadableImage("Image $source is not a picture in a local file or resource")
                        }
                    }
                }
            }

            is VectorView -> {
                control.drawing = props.optJSONObject("drawing")
            }
        }

        outer.invalidate()
    }

    /** The URI of a `file://` or `android.resource://` source or a file's own path, or null for any other. */
    private fun localImage(source: String): Uri? {
        val uri = Uri.parse(source)

        return when (uri.scheme) {
            null -> Uri.fromFile(java.io.File(source))
            "file", "android.resource" -> uri
            else -> null
        }
    }

    /** A debuggable build stops on a picture it cannot show; a release build logs it and shows nothing. */
    private fun unreadableImage(message: String) {
        check(context.applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE == 0) { message }
        android.util.Log.e("leptoskit", message)
    }

    /** `asset://<path>`: a file in the app's `assets/` folder, packed under the APK's `assets/`. */
    private fun assetBitmap(source: String): Bitmap? {
        val relative = source.removePrefix(ASSET_SCHEME)
        val inside =
            relative.isNotEmpty() && '\\' !in relative && '\u0000' !in relative &&
                relative.split('/').none { it.isEmpty() || it == "." || it == ".." }

        if (!inside) {
            unreadableImage("$source is not an asset path inside the app's assets folder")
            return null
        }

        val path = "assets/$relative"
        val bitmap =
            try {
                context.assets.open(path).use(android.graphics.BitmapFactory::decodeStream)
            } catch (_: java.io.IOException) {
                null
            }

        if (bitmap == null) {
            unreadableImage("Image $source is not in the app, or is not a PNG, JPEG, or WebP (looked for $path in the APK's assets)")
        }

        return bitmap
    }

    private fun enabled(node: Node): Boolean {
        var current: Node? = node

        while (current != null) {
            if (current.props.optBoolean("hidden") || !current.props.optBoolean("enabled", true)) return false
            current = current.parent?.let(nodes::get)
        }

        return true
    }

    private fun visible(node: Node): Boolean {
        var current: Node? = node

        while (current != null) {
            if (current.props.optBoolean("hidden")) return false
            current = current.parent?.let(nodes::get)
        }

        return true
    }

    private fun refresh() {
        nodes.values.forEach { node ->
            val interactive = enabled(node) && foreground
            val previouslyEnabled = node.control?.isEnabled == true
            node.outer.isEnabled = interactive
            node.control?.isEnabled = interactive
            node.scroll?.vertical?.isEnabled = interactive

            if (!interactive && previouslyEnabled) node.scroll?.let(::stopFling)

            if (!interactive && node.outer.hasFocus()) node.outer.clearFocus()

            if (node.control is ProgressBar) {
                val requested = node.kind != "activity_indicator" || node.props.optBoolean("running", true)
                val running = requested && visible(node) && foreground
                node.control.visibility = if (running) View.VISIBLE else View.INVISIBLE
                node.control.indeterminateDrawable?.setVisible(running, false)
                val animation = node.control.indeterminateDrawable as? Animatable

                if (node.control.isIndeterminate && running) animation?.start() else animation?.stop()
            }
        }
    }

    /**
     * Stops a running fling. A zero-velocity fling replaces it at the current
     * offset; finishing that fling immediately keeps a view that is not drawing,
     * such as one in a backgrounded Activity, from later snapping back to this
     * offset over newer scroll positions on its next frame.
     */
    private fun stopFling(scroll: ScrollParts) {
        scroll.horizontal.fling(0)
        scroll.horizontal.computeScroll()
        scroll.vertical.fling(0)
        scroll.vertical.computeScroll()
    }

    private fun stopAnimation(node: Node) {
        (node.control as? ProgressBar)?.let { (it.indeterminateDrawable as? Animatable)?.stop() }
    }

    private fun resizeScroll(node: Node) {
        val owner = if (node.scroll != null) node else node.parent?.let(nodes::get)

        val scroll = owner?.scroll ?: return
        var width =
            owner.outer.frame
                .width()
                .roundToInt()
                .coerceAtLeast(0)
        var height =
            owner.outer.frame
                .height()
                .roundToInt()
                .coerceAtLeast(0)
        owner.children.forEach { id ->
            nodes[id]?.outer?.frame?.let {
                width = max(width, ceil(it.right.toDouble()).toInt())
                height =
                    max(height, ceil(it.bottom.toDouble()).toInt())
            }
        }
        owner.content.layoutParams = FrameLayout.LayoutParams(width, height)

        scroll.vertical.layoutParams =
            FrameLayout.LayoutParams(
                width,
                owner.outer.frame
                    .height()
                    .roundToInt()
                    .coerceAtLeast(0),
            )
        scroll.horizontal.requestLayout()
    }

    /** The text the app gives a field. */
    private fun fieldText(props: JSONObject): String? = props.string("value") ?: props.string("text")

    private fun emit(
        id: Long,
        kind: Int,
        value: Double = 0.0,
        text: String = "",
    ) {
        if (applying > 0 || closed) return
        val node = nodes[id] ?: return
        if (!foreground || !enabled(node)) {
            suppress {
                update(node)
                refresh()
            }

            return
        }
        nativeEvent(handle, id, kind, value, text)
        // The callback may replace or delete the firing node. Always restore
        // the newest controlled description, never the captured old props.
        nodes[id]?.let { current ->
            suppress {
                update(current)
                refresh()
            }
        }
    }

    /** Scrolls a view to the offset it was given, once its content is laid out. */
    private fun scrollToOffset(node: Node) {
        val scroll = node.scroll ?: return
        val offset = node.props.optJSONObject("scroll_offset") ?: return
        val x = px(offset.getDouble("x")).roundToInt()
        val y = px(offset.getDouble("y")).roundToInt()
        val animated = offset.optBoolean("animated")
        val move = {
            if (animated) {
                scroll.horizontal.smoothScrollTo(x, 0)
                scroll.vertical.smoothScrollTo(0, y)
            } else {
                scroll.horizontal.scrollTo(x, 0)
                scroll.vertical.scrollTo(0, y)
            }
        }

        if (scroll.horizontal.isLaidOut && !scroll.horizontal.isLayoutRequested) return move()

        scroll.horizontal.addOnLayoutChangeListener(
            object : View.OnLayoutChangeListener {
                override fun onLayoutChange(
                    view: View,
                    left: Int,
                    top: Int,
                    right: Int,
                    bottom: Int,
                    oldLeft: Int,
                    oldTop: Int,
                    oldRight: Int,
                    oldBottom: Int,
                ) {
                    view.removeOnLayoutChangeListener(this)
                    move()
                }
            },
        )
    }

    private fun scrollEvent(
        id: Long,
        x: Int,
        y: Int,
    ) {
        emit(id, 7, text = "[${x / density},${y / density}]")
    }

    private fun moveRadio(
        id: Long,
        forwards: Boolean,
    ) {
        val node = nodes[id] ?: return
        if (!enabled(node)) return
        val group = node.props.string("radio_group") ?: return
        var root = node

        while (root.parent != null) root = nodes[root.parent] ?: break
        val members = mutableListOf<Node>()

        fun visit(current: Node) {
            if (current.kind == "radio" && current.props.string("radio_group") == group && enabled(current)) members.add(current)
            current.children.forEach { child -> nodes[child]?.let(::visit) }
        }
        visit(root)
        val position = members.indexOf(node)

        if (position < 0 || members.isEmpty()) return
        val next = members[(position + if (forwards) 1 else members.size - 1) % members.size]
        next.control?.requestFocus()
        emit(next.id, 5, 1.0)
    }

    private fun decorative(view: View) {
        view.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        view.isFocusable = false
        view.isClickable = false

        if (view is ViewGroup) repeat(view.childCount) { decorative(view.getChildAt(it)) }
    }

    private class GatedHorizontalScrollView(
        context: Context,
    ) : HorizontalScrollView(context) {
        override fun dispatchTouchEvent(event: android.view.MotionEvent): Boolean = isEnabled && super.dispatchTouchEvent(event)

        override fun dispatchKeyEvent(event: KeyEvent): Boolean = isEnabled && super.dispatchKeyEvent(event)

        override fun dispatchGenericMotionEvent(event: android.view.MotionEvent): Boolean =
            isEnabled && super.dispatchGenericMotionEvent(event)

        override fun performAccessibilityAction(
            action: Int,
            arguments: android.os.Bundle?,
        ): Boolean = isEnabled && super.performAccessibilityAction(action, arguments)
    }

    private class GatedScrollView(
        context: Context,
    ) : ScrollView(context) {
        override fun dispatchTouchEvent(event: android.view.MotionEvent): Boolean = isEnabled && super.dispatchTouchEvent(event)

        override fun dispatchKeyEvent(event: KeyEvent): Boolean = isEnabled && super.dispatchKeyEvent(event)

        override fun dispatchGenericMotionEvent(event: android.view.MotionEvent): Boolean =
            isEnabled && super.dispatchGenericMotionEvent(event)

        override fun performAccessibilityAction(
            action: Int,
            arguments: android.os.Bundle?,
        ): Boolean = isEnabled && super.performAccessibilityAction(action, arguments)
    }

    private class SurfaceDrawable(
        private val background: Int,
        private val border: Int,
        private val edges: FloatArray,
        private val radius: Float,
    ) : Drawable() {
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG)

        override fun draw(canvas: Canvas) {
            val rect = RectF(bounds)
            paint.style = Paint.Style.FILL
            paint.color = background
            canvas.drawRoundRect(rect, radius, radius, paint)

            val top = edges[0]
            val right = edges[1]
            val bottom = edges[2]
            val left = edges[3]
            val uniform = top > 0f && top == right && top == bottom && top == left

            if (uniform) {
                // Match the previous rounded stroke for a full `border`.
                val stroke = top
                val strokeRect = RectF(rect)

                strokeRect.inset(stroke / 2, stroke / 2)
                paint.style = Paint.Style.STROKE
                paint.strokeWidth = stroke
                paint.color = border
                canvas.drawRoundRect(
                    strokeRect,
                    (radius - stroke / 2).coerceAtLeast(0f),
                    (radius - stroke / 2).coerceAtLeast(0f),
                    paint,
                )
            } else if (top > 0f || right > 0f || bottom > 0f || left > 0f) {
                // Per-edge utilities paint axis-aligned inset strokes so
                // `border-t` / `border-l-2` match the web and terminal.
                paint.style = Paint.Style.STROKE
                paint.color = border

                if (top > 0f) {
                    paint.strokeWidth = top
                    canvas.drawLine(rect.left, rect.top + top / 2, rect.right, rect.top + top / 2, paint)
                }

                if (bottom > 0f) {
                    paint.strokeWidth = bottom
                    canvas.drawLine(rect.left, rect.bottom - bottom / 2, rect.right, rect.bottom - bottom / 2, paint)
                }

                if (left > 0f) {
                    paint.strokeWidth = left
                    canvas.drawLine(rect.left + left / 2, rect.top, rect.left + left / 2, rect.bottom, paint)
                }

                if (right > 0f) {
                    paint.strokeWidth = right
                    canvas.drawLine(rect.right - right / 2, rect.top, rect.right - right / 2, rect.bottom, paint)
                }
            }
        }

        override fun setAlpha(alpha: Int) {
            paint.alpha = alpha
        }

        override fun setColorFilter(filter: android.graphics.ColorFilter?) {
            paint.colorFilter = filter
        }

        @Deprecated("Deprecated in Android")
        override fun getOpacity(): Int = android.graphics.PixelFormat.TRANSLUCENT
    }

    /**
     * Draws a shared vector drawing. The view box maps onto this view's bounds,
     * and the points are mapped before each path is built, so a fixed stroke
     * stays in layout units however the drawing scales, while a stroke scaling
     * with the drawing grows by the square root of its area scale. Paths and
     * dash effects are rebuilt only when the drawing or the size changes, never
     * while drawing.
     */
    private class VectorView(
        context: Context,
        private val density: Float,
    ) : View(context) {
        private class Shape(
            val path: Path,
            val fill: Int?,
            val stroke: Int?,
            val strokeWidth: Float,
            val cap: Paint.Cap,
            val join: Paint.Join,
            val miter: Float,
            /** The dash pattern in pixels, or null for a solid stroke. */
            val dashes: DashPathEffect?,
        )

        private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        private var encoded: String? = null
        private var shapes = emptyArray<Shape>()

        var drawing: JSONObject? = null
            set(value) {
                val next = value?.toString()

                if (next == encoded) return
                encoded = next
                field = value
                rebuild()
                invalidate()
            }

        override fun getAccessibilityClassName(): CharSequence = ImageView::class.java.name

        override fun onSizeChanged(
            width: Int,
            height: Int,
            previousWidth: Int,
            previousHeight: Int,
        ) {
            super.onSizeChanged(width, height, previousWidth, previousHeight)
            rebuild()
        }

        override fun onDraw(canvas: Canvas) {
            for (shape in shapes) {
                shape.fill?.let {
                    paint.style = Paint.Style.FILL
                    paint.color = it
                    paint.pathEffect = null
                    canvas.drawPath(shape.path, paint)
                }
                shape.stroke?.let {
                    paint.style = Paint.Style.STROKE
                    paint.color = it
                    paint.strokeWidth = shape.strokeWidth
                    paint.strokeCap = shape.cap
                    paint.strokeJoin = shape.join
                    paint.strokeMiter = shape.miter
                    paint.pathEffect = shape.dashes
                    canvas.drawPath(shape.path, paint)
                }
            }
        }

        private fun rebuild() {
            val drawing = drawing

            if (drawing == null) {
                shapes = emptyArray()

                return
            }

            val box = drawing.getJSONObject("view_box")
            val minX = box.getDouble("min_x").toFloat()
            val minY = box.getDouble("min_y").toFloat()
            val boxWidth = box.getDouble("width").toFloat()

            val boxHeight = box.getDouble("height").toFloat()
            val frameWidth = width.toFloat()
            val frameHeight = height.toFloat()
            val scaleX: Float
            val scaleY: Float
            val offsetX: Float
            val offsetY: Float
            val scaling = drawing.optString("scaling", "fit")

            if (scaling == "stretch") {
                scaleX = frameWidth / boxWidth
                scaleY = frameHeight / boxHeight
                offsetX = -minX * scaleX
                offsetY = -minY * scaleY
            } else {
                val scale =
                    if (scaling == "fill") {
                        max(frameWidth / boxWidth, frameHeight / boxHeight)
                    } else {
                        min(frameWidth / boxWidth, frameHeight / boxHeight)
                    }

                // Omitted when centred on both axes.
                val align = drawing.optJSONObject("align")
                scaleX = scale
                scaleY = scale
                offsetX = (frameWidth - boxWidth * scale) * alignFactor(align?.optString("x")) - minX * scale
                offsetY = (frameHeight - boxHeight * scale) * alignFactor(align?.optString("y")) - minY * scale
            }

            // Pixels per stroke unit: layout units for a fixed stroke, view box
            // units for one scaling with the drawing.
            val drawingStrokeScale = sqrt(abs(scaleX * scaleY))
            val paths = drawing.optJSONArray("paths") ?: JSONArray()
            shapes =
                Array(paths.length()) { index ->
                    val entry = paths.getJSONObject(index)
                    val path =
                        Path().apply {
                            fillType =
                                if (entry.optString("fill_rule") == "evenodd") {
                                    Path.FillType.EVEN_ODD
                                } else {
                                    Path.FillType.WINDING
                                }
                        }

                    // Canonical path data: absolute M, L, Q, C, and Z, every
                    // token separated by exactly one space.
                    val data = entry.getString("data")

                    if (data.isNotEmpty()) {
                        val tokens = data.split(' ')
                        var position = 0

                        fun x(): Float = tokens[position++].toFloat() * scaleX + offsetX

                        fun y(): Float = tokens[position++].toFloat() * scaleY + offsetY

                        while (position < tokens.size) {
                            when (val command = tokens[position++]) {
                                "M" -> path.moveTo(x(), y())
                                "L" -> path.lineTo(x(), y())
                                "Q" -> path.quadTo(x(), y(), x(), y())
                                "C" -> path.cubicTo(x(), y(), x(), y(), x(), y())
                                "Z" -> path.close()
                                else -> error("Unknown vector path command $command")
                            }
                        }
                    }

                    val stroke = entry.optJSONObject("stroke")
                    val strokeScale = if (stroke?.optString("scaling") == "drawing") drawingStrokeScale else density
                    val strokeWidth = (stroke?.getDouble("width") ?: 0.0).toFloat() * strokeScale
                    // Present only for a dashed stroke, always with an even
                    // number of lengths.
                    val dashes = stroke?.optJSONArray("dashes")
                    val dashOffset = (stroke?.optDouble("dash_offset", 0.0) ?: 0.0).toFloat()
                    Shape(
                        path,
                        if (entry.isNull("fill")) null else rgbaToArgb(entry.getLong("fill")),
                        // Android draws a zero width as a hairline; a stroke
                        // scaled to nothing draws nothing.
                        if (strokeWidth > 0f) stroke?.let { rgbaToArgb(it.getLong("color")) } else null,
                        strokeWidth,
                        when (stroke?.optString("cap")) {
                            "round" -> Paint.Cap.ROUND
                            "square" -> Paint.Cap.SQUARE
                            else -> Paint.Cap.BUTT
                        },
                        when (stroke?.optString("join")) {
                            "round" -> Paint.Join.ROUND
                            "bevel" -> Paint.Join.BEVEL
                            else -> Paint.Join.MITER
                        },
                        (stroke?.optDouble("miter_limit", MITER_LIMIT) ?: MITER_LIMIT).toFloat(),
                        if (dashes == null || dashes.length() == 0 || strokeWidth <= 0f) {
                            null
                        } else {
                            DashPathEffect(
                                FloatArray(dashes.length()) { dashes.getDouble(it).toFloat() * strokeScale },
                                dashOffset * strokeScale,
                            )
                        },
                    )
                }
        }

        private companion object {
            /** The shared `Stroke::MITER_LIMIT`, omitted from the wire. */
            const val MITER_LIMIT = 4.0

            /** The share of the spare space placed before a fitted or filled drawing. */
            fun alignFactor(align: String?): Float =
                when (align) {
                    "start" -> 0f
                    "end" -> 1f
                    else -> 0.5f
                }
        }
    }

    /** Ignores toolkit intrinsic minima; Yoga owns every outer allocation. */
    private open class ExactGroup(
        context: Context,
    ) : ViewGroup(context) {
        var frame = RectF()
        var fill: View? = null
        var radius = 0f
        var clipping = false

        init {
            clipChildren = false
            clipToPadding = false
        }

        var routesPointers = false
        var pointerRouter: ((android.view.MotionEvent) -> Boolean)? = null

        fun pass(event: android.view.MotionEvent): Boolean = super.dispatchTouchEvent(event)

        override fun dispatchTouchEvent(event: android.view.MotionEvent): Boolean {
            if (event.actionMasked == android.view.MotionEvent.ACTION_DOWN) {
                val editor = findFocus() as? EditText

                if (editor != null) {
                    val bounds = Rect()

                    if (!editor.getGlobalVisibleRect(bounds) || !bounds.contains(event.rawX.toInt(), event.rawY.toInt())) {
                        isFocusableInTouchMode = true
                        requestFocus()
                        editor.clearFocus()

                        (context.getSystemService(Context.INPUT_METHOD_SERVICE) as android.view.inputmethod.InputMethodManager)
                            .hideSoftInputFromWindow(editor.windowToken, 0)
                    }
                }
            }

            val router = pointerRouter
            if (!routesPointers || router == null) {
                return super.dispatchTouchEvent(event)
            }

            return router(event)
        }

        // Like FrameLayout, a container that never scrolls shows a child's
        // pressed state on touch down; scroll views still delay it.
        override fun shouldDelayChildPressedState(): Boolean = false

        override fun onMeasure(
            widthMeasureSpec: Int,
            heightMeasureSpec: Int,
        ) {
            val width = measuredExtent(widthMeasureSpec, layoutParams?.width ?: 0)
            val height = measuredExtent(heightMeasureSpec, layoutParams?.height ?: 0)
            setMeasuredDimension(width, height)
            repeat(childCount) { index ->
                val child = getChildAt(index)
                val rect = (child as? ExactGroup)?.frame
                child.measure(
                    MeasureSpec.makeMeasureSpec(
                        (rect?.let { it.right.roundToInt() - it.left.roundToInt() } ?: width).coerceAtLeast(0),
                        MeasureSpec.EXACTLY,
                    ),
                    MeasureSpec.makeMeasureSpec(
                        (
                            rect?.let { it.bottom.roundToInt() - it.top.roundToInt() }
                                ?: height
                        ).coerceAtLeast(0),
                        MeasureSpec.EXACTLY,
                    ),
                )
            }
        }

        override fun onLayout(
            changed: Boolean,
            left: Int,
            top: Int,
            right: Int,
            bottom: Int,
        ) {
            repeat(childCount) { index ->
                val child = getChildAt(index)
                val rect = (child as? ExactGroup)?.frame
                if (rect !=
                    null
                ) {
                    child.layout(rect.left.roundToInt(), rect.top.roundToInt(), rect.right.roundToInt(), rect.bottom.roundToInt())
                } else {
                    child.layout(0, 0, width, height)
                }
            }
        }

        private fun measuredExtent(
            spec: Int,
            desired: Int,
        ): Int =
            when (MeasureSpec.getMode(spec)) {
                MeasureSpec.EXACTLY -> MeasureSpec.getSize(spec)
                MeasureSpec.AT_MOST -> desired.coerceAtLeast(0).coerceAtMost(MeasureSpec.getSize(spec))
                else -> desired.coerceAtLeast(0)
            }

        override fun draw(canvas: Canvas) {
            if (!clipping) {
                super.draw(canvas)

                return
            }

            val saved = canvas.save()
            val path = Path().apply { addRoundRect(0f, 0f, width.toFloat(), height.toFloat(), radius, radius, Path.Direction.CW) }
            canvas.clipPath(path)
            super.draw(canvas)
            canvas.restoreToCount(saved)
        }
    }

    /**
     * A platform button that reports the pressed state its ripple follows:
     * held by a finger that stays near it, or by a key.
     */
    private class PressButton(
        context: Context,
    ) : Button(context) {
        var onPressedChanged: ((Boolean) -> Unit)? = null

        override fun setPressed(pressed: Boolean) {
            val changed = pressed != isPressed
            super.setPressed(pressed)

            if (changed) onPressedChanged?.invoke(pressed)
        }

        override fun onDraw(canvas: Canvas) {
            if (!TextLayout.draw(this, canvas)) super.onDraw(canvas)
        }
    }

    /** The shared tree's text. Its ink is not clipped to its frame; see [TextLayout.draw]. */
    private class Label(
        context: Context,
    ) : TextView(context) {
        override fun onDraw(canvas: Canvas) {
            if (!TextLayout.draw(this, canvas)) super.onDraw(canvas)
        }
    }

    private class PressableGroup(
        context: Context,
    ) : ExactGroup(context) {
        var onPressedChanged: ((Boolean) -> Unit)? = null

        init {
            isClickable = true
            isFocusable = true
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_YES
        }

        override fun setPressed(pressed: Boolean) {
            val changed = pressed != isPressed
            super.setPressed(pressed)
            if (changed) onPressedChanged?.invoke(pressed)
        }

        override fun onInterceptTouchEvent(event: android.view.MotionEvent): Boolean = true

        override fun getAccessibilityClassName(): CharSequence = Button::class.java.name

        override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
            super.onInitializeAccessibilityNodeInfo(info)
            info.isClickable = isEnabled

            if (isEnabled) info.addAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_CLICK)
        }

        override fun onKeyDown(
            code: Int,
            event: KeyEvent,
        ): Boolean {
            if (code == KeyEvent.KEYCODE_SPACE || code == KeyEvent.KEYCODE_ENTER || code == KeyEvent.KEYCODE_DPAD_CENTER) {
                if (isEnabled && event.repeatCount == 0) isPressed = true

                return true
            }

            return super.onKeyDown(code, event)
        }

        override fun onKeyUp(
            code: Int,
            event: KeyEvent,
        ): Boolean {
            if (code == KeyEvent.KEYCODE_SPACE || code == KeyEvent.KEYCODE_ENTER || code == KeyEvent.KEYCODE_DPAD_CENTER) {
                val activate = isPressed && isEnabled && !event.isCanceled
                isPressed = false

                if (activate) performClick()

                return true
            }

            return super.onKeyUp(code, event)
        }
    }

    companion object {
        const val SLIDER_STEPS = 1_000_000
        private const val ASSET_SCHEME = "asset://"

        /** A `Modal` or `Popover` asks to be closed. */
        private const val DISMISS = 12

        /** Words for roles that no class of Android's stands for, for an app without its own. */
        private val ROLE_WORDS = mapOf("link" to "Link", "tab" to "Tab")

        /** In milliseconds. Android sends one change of a view twice within a few of them. */
        private const val CHANGE_PAUSE = 100L

        /** Has TalkBack say each change of a view, as Android's support library asks for it. */
        private fun sayEveryChange(info: AccessibilityNodeInfo) {
            if (Build.VERSION.SDK_INT >= 34) {
                info.minDurationBetweenContentChanges = Duration.ofMillis(CHANGE_PAUSE)
            } else {
                info.extras.putLong(
                    "androidx.view.accessibility.AccessibilityNodeInfoCompat.MIN_DURATION_BETWEEN_CONTENT_CHANGES_KEY",
                    CHANGE_PAUSE,
                )
            }
        }

        /** The classes TalkBack reads as on or off, from their state in words. */
        private val TOGGLES = setOf("android.widget.Switch", "android.widget.ToggleButton")

        private val HEADERS = setOf("columnheader", "rowheader")

        private val CELLS = HEADERS + setOf("cell", "gridcell")

        private val ROW = setOf("row")

        private val TABLES = setOf("table", "grid", "treegrid")

        /** Roles whose items TalkBack counts, and those of the items. */
        private val LISTS = setOf("list", "listbox", "menu", "menubar", "radiogroup", "tablist", "tree", "feed")

        private val LISTED =
            setOf("listitem", "option", "menuitem", "menuitemcheckbox", "menuitemradio", "radio", "tab", "treeitem", "article")

        /** Parts of a list or a table that TalkBack stops at once, for all the text in them. */
        private val ITEMS = CELLS + setOf("listitem", "treeitem")

        /** Roles read as one thing. The same list as `Role::reads_as_one` in `leptoskit_native`. */
        private val READ_AS_ONE =
            setOf(
                "button",
                "checkbox",
                "heading",
                "img",
                "link",
                "math",
                "menuitem",
                "menuitemcheckbox",
                "menuitemradio",
                "meter",
                "option",
                "paragraph",
                "progressbar",
                "radio",
                "scrollbar",
                "separator",
                "slider",
                "switch",
                "tab",
                "term",
                "time",
                "tooltip",
            )

        private val RADIO_KEYS =
            setOf(KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_DPAD_RIGHT, KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_DPAD_DOWN)

        @JvmStatic private external fun nativeEvent(
            handle: Long,
            id: Long,
            kind: Int,
            value: Double,
            text: String,
        )

        @JvmStatic private external fun nativePointer(
            handle: Long,
            pointer: Long,
            phase: Int,
            x: Float,
            y: Float,
            timeMs: Long,
            kind: Int,
        ): Long

        @JvmStatic private external fun nativeGestureAdvance(
            handle: Long,
            timeMs: Long,
        ): Long

        /** Pure per-call platform measurement; safe from an attached Rust worker. */
        @JvmStatic fun measureText(
            text: String,
            fontSize: Float,
            weight: Int,
            width: Float,
            density: Float,
            rtl: Boolean = false,
        ): FloatArray {
            val paint =
                TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
                    textSize = fontSize * density
                    typeface = TextLayout.typeface(weight)
                }
            val desired = Layout.getDesiredWidth(text, paint)
            val limit =
                when {
                    width == -1f -> desired
                    width == -2f -> text.split(Regex("\\s+")).maxOfOrNull { Layout.getDesiredWidth(it, paint) } ?: 0f
                    else -> width * density
                }
            val layout =
                TextLayout.layout(
                    text,
                    paint,
                    ceil(limit.toDouble()).toInt().coerceAtLeast(1),
                    if (rtl) TextDirectionHeuristics.RTL else TextDirectionHeuristics.LTR,
                )
            var actual = 0f
            repeat(layout.lineCount) { actual = max(actual, layout.getLineWidth(it)) }
            val pixelWidth = ceil(actual.coerceAtMost(limit.coerceAtLeast(0f)).toDouble()).toFloat()

            return floatArrayOf(pixelWidth / density, layout.height / density)
        }
    }
}

/**
 * Tells autofill services what a field holds, from its `autocomplete`
 * hint. A password field without one holds the person's password; other
 * fields without one stay out of autofill.
 */
private fun autofill(
    field: EditText,
    kind: String,
    autocomplete: String?,
) {
    val hint =
        autocomplete?.lowercase()?.split(Regex("\\s+"))?.firstNotNullOfOrNull(::autofillHint)
            ?: View.AUTOFILL_HINT_PASSWORD.takeIf { kind == "password_input" }
    // Android appends hints of its own, such as `passwordAuto` on a password
    // field, so only the leading hint is ours to compare.
    if (field.autofillHints?.firstOrNull() != hint) field.setAutofillHints(*listOfNotNull(hint).toTypedArray())
    field.importantForAutofill = if (hint == null) View.IMPORTANT_FOR_AUTOFILL_NO else View.IMPORTANT_FOR_AUTOFILL_YES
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

/**
 * Everything that decides where text breaks and how tall its lines are, for
 * [WidgetHost.measureText] and the views that draw what it measured. Lines
 * break by glyph advances, as CSS breaks them: since Android 15 a text view
 * breaks by glyph bounds unless told otherwise, and would wrap the last glyph
 * of a word whose ink reaches past its advances.
 */
internal object TextLayout {
    /** The size of body text at the standard setting, to which `TextScale` applies the whole factor. */
    private const val BODY_TEXT = 17f
    private const val BREAK_STRATEGY = Layout.BREAK_STRATEGY_SIMPLE
    private const val HYPHENATION = Layout.HYPHENATION_FREQUENCY_NONE

    /**
     * How much larger than usual the user wants body text. Android 14 scales large text less than small
     * text, so this asks about body text rather than reading `fontScale`.
     */
    fun scale(metrics: DisplayMetrics): Float =
        TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, BODY_TEXT, metrics) / metrics.density / BODY_TEXT

    /** How much heavier than the app asks for every text view draws, for someone who turned on bold text. */
    @Volatile private var heavier = 0

    fun follow(configuration: Configuration) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return
        val adjustment = configuration.fontWeightAdjustment
        heavier = if (adjustment == Configuration.FONT_WEIGHT_ADJUSTMENT_UNDEFINED) 0 else adjustment
    }

    /** The typeface a text view given the system font at CSS [weight] draws in. */
    fun typeface(weight: Int): Typeface {
        val drawn = (weight + heavier).coerceIn(FontStyle.FONT_WEIGHT_MIN, FontStyle.FONT_WEIGHT_MAX)

        return Typeface.create(Typeface.DEFAULT, drawn, false)
    }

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
            .setUseLineSpacingFromFallbacks(false)
            .apply {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM) setUseBoundsForWidth(false)
            }.build()

    /** Makes [view] lay its text out as [layout] does. */
    fun apply(view: TextView) {
        view.includeFontPadding = false
        view.breakStrategy = BREAK_STRATEGY
        view.hyphenationFrequency = HYPHENATION
        view.isFallbackLineSpacing = false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM) view.useBoundsForWidth = false
    }

    /**
     * Draws a label's laid-out text where [TextView] does, without clipping it
     * to the view: CSS shows the ink that reaches past a line's box. Returns
     * false before the view has a layout to draw.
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

/** A checkbox that can be half ticked, for which Android has no picture: a line in its empty box. */
private class HalfCheckBox(
    context: Context,
) : CheckBox(context) {
    var mixed = false
        set(value) {
            if (field != value) invalidate()
            field = value
        }

    private val line = Paint(Paint.ANTI_ALIAS_FLAG)

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        if (!mixed) return
        val box = buttonDrawable?.bounds ?: return
        // Android draws the box on a grid of 32, 18 wide.
        val unit = box.width() / 32f
        line.color = buttonTintList?.getColorForState(drawableState, 0) ?: currentTextColor
        val x = scrollX + box.exactCenterX()
        canvas.drawRect(x - 5 * unit, box.exactCenterY() - unit, x + 5 * unit, box.exactCenterY() + unit, line)
    }
}

/** Whether a `Checkbox` is half ticked, which is shown instead of `checked`. */
private fun JSONObject.mixed(): Boolean = optJSONObject("extra")?.optJSONObject("indeterminate")?.optBoolean("Bool") == true

private fun JSONObject.string(name: String): String? = if (isNull(name)) null else getString(name)

private fun JSONObject.number(
    name: String,
    fallback: Double = 0.0,
): Double = if (isNull(name)) fallback else getDouble(name)

private fun JSONObject.color(
    name: String,
    fallback: Int,
): Int {
    if (isNull(name)) return fallback
    return rgbaToArgb(getLong(name))
}

/** Converts a shared packed 0xRRGGBBAA color to Android's 0xAARRGGBB. */
private fun rgbaToArgb(rgba: Long): Int = ((rgba and 0xff) shl 24 or (rgba ushr 8)).toInt()
