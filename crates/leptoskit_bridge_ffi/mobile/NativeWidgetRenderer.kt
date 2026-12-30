package dev.leptoskit.mobile

import android.animation.Animator
import android.animation.AnimatorListenerAdapter
import android.animation.TimeAnimator
import android.animation.TimeInterpolator
import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.DashPathEffect
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PointF
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.text.Editable
import android.text.InputType
import android.text.SpannableString
import android.text.Spanned
import android.text.TextPaint
import android.text.TextUtils
import android.text.TextWatcher
import android.text.style.StyleSpan
import android.util.TypedValue
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.ViewTreeObserver
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.animation.LinearInterpolator
import android.view.animation.PathInterpolator
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.CheckBox
import android.widget.CompoundButton
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.ImageView
import android.widget.ProgressBar
import android.widget.RadioButton
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.Switch
import android.widget.TextView
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

internal class NativeRiveImage(
    context: Context,
) : ImageView(context)

internal class NativeWidgetRenderer(
    private val root: FrameLayout,
    private val event: (Long, Int, String) -> Unit,
    /** Offers a key press to the app: the node, the press as JSON, and whether it types in a field. */
    private val key: (Long, String, Boolean) -> Boolean = { _, _, _ -> false },
    /** Whether the guest answers events later, on its own thread, and [settleEdits] follows. */
    private val answersLater: Boolean = false,
    private val canvasChanged: (Int?) -> Unit = {},
) {
    private val context get() = root.context
    private val density get() = root.resources.displayMetrics.density
    private val widgets = mutableMapOf<Long, View>()
    private val controlProps = mutableMapOf<Long, WidgetProps>()

    /** Fields holding text the guest has not answered yet, which is newer than the value it last rendered. */
    private val edited = LinkedHashSet<Long>()

    /** Keys held down whose press the app took. */
    private val takenKeys = mutableSetOf<Int>()

    /** The `id` the app gave each widget that has one, which overlays name as what takes focus. */
    private val names = mutableMapOf<Long, String>()

    /**
     * Deleted plain containers and labels, kept for the next screen to reuse
     * as React Native does: constructing a `TextView` costs far more than
     * restyling one, and [NativeWidgetProps] sets every property it owns.
     */
    private val recycledViews = ArrayList<FrameLayout>()
    private val recycledTexts = ArrayList<NativeLabel>()
    private val riveBitmaps = mutableMapOf<Long, Bitmap>()

    /** Scroll views that moved since they last reported their offset. */
    private val movedScrolls = LinkedHashSet<Long>()

    /** Scroll views whose target changed in the batch being applied. */
    private val retargeted = ArrayList<NativeScrollView>()

    /** Active `NativeOverlayView` node ids, so `presentOverlays` is O(1) when empty. */
    private val overlayIds = LinkedHashSet<Long>()

    /** Active `EditText` node ids, so `configureEditors` skips tree traversal when empty. */
    private val editorIds = LinkedHashSet<Long>()

    /** Active `NativeRiveImage` node ids for `visibleRiveNodes`. */
    private val riveIds = LinkedHashSet<Long>()

    /** The widget this batch asks to focus once, through `Element::focus_on`. */
    private var focusTarget: Long? = null

    /** Where TalkBack's cursor is as a batch starts. */
    private var cursor: View? = null
    private val screenReaders = context.getSystemService(AccessibilityManager::class.java)

    /** Whether TalkBack, or a screen reader like it, moves a cursor of its own over the page. */
    internal var explored: () -> Boolean = { screenReaders?.isTouchExplorationEnabled == true }

    /** The control TalkBack goes back to once the menu that hung from it is gone. */
    private var returning: View? = null
    var onRiveViewportChange: (() -> Unit)? = null
    private val props = NativeWidgetProps { density }
    private val motion = NativeMotion { density }
    var applying = false
        private set

    /**
     * The root widget's opaque background. Like a browser painting the whole
     * canvas with the root element's background, the host paints it behind the
     * system bars; null leaves the host's own background.
     */
    var canvas: Int? = null
        private set
    private var rootId: Long? = null

    /** The DevTools highlight and picking, in apps `leptoskit dev` reports to a hub. */
    private var devtools: NativeDevtoolsOverlay? = null

    /** What a guided review says, while there is one. */
    private var panel: NativeDevtoolsPanel? = null

    /** Adds the DevTools overlay above the app, once the first app reports to a hub. */
    fun attachDevtools() {
        if (devtools != null || !NativeDevtools.active()) return
        val overlay = NativeDevtoolsOverlay(context, widgets::get, ::nodeOf, { density }, ::guide)
        root.addView(overlay, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT))
        devtools = overlay
    }

    /** Shows what a guided review says above everything else, or nothing. */
    private fun guide(says: NativePanel?) {
        if (says == null) {
            panel?.let(root::removeView)
            panel = null

            return
        }

        val shown =
            panel ?: NativeDevtoolsPanel(context) { button, written ->
                NativeDevtools.press(button.toByteArray(Charsets.UTF_8), written.toByteArray(Charsets.UTF_8))
            }.also {
                it.attach(root)
                panel = it
            }
        shown.show(says)
    }

    /** The node `view` draws, when the renderer made it. */
    private fun nodeOf(view: View): Long? = (view.tag as? Long)?.takeIf { widgets[it] === view }

    fun clear() {
        devtools?.let(root::removeView)
        devtools = null
        guide(null)
        onRiveViewportChange = null
        widgets.values.forEach {
            (it as? NativeOverlayView)?.hide()
            (it as? ImageView)?.setImageDrawable(null)
            (it as? NativeScene3dView)?.close()
            (it as? NativeVideoView)?.close()
            (it as? NativeCameraView)?.close()
            (it as? NativeMapView)?.close()
            (it as? NativeLivePhotoView)?.close()
        }
        riveBitmaps.clear()
        movedScrolls.clear()
        retargeted.clear()
        overlayIds.clear()
        editorIds.clear()
        riveIds.clear()
        motion.clear()

        widgets.clear()
        controlProps.clear()
        edited.clear()
        names.clear()

        recycledViews.clear()
        recycledTexts.clear()
    }

    /** The Rive views on screen now, for the guest thread to advance. */
    fun visibleRiveNodes(): LongArray {
        if (riveIds.isEmpty()) return LongArray(0)

        return riveIds.filter(::riveVisible).toLongArray()
    }

    fun riveVisible(id: Long): Boolean {
        val view = widgets[id] ?: return false
        return view.isShown && view.getGlobalVisibleRect(Rect())
    }

    /** JNI lends a read-only buffer only for this synchronous upload. */
    fun presentRive(
        id: Long,
        width: Int,
        height: Int,
        pixels: ByteBuffer,
    ): Boolean {
        require(width in 1..4096 && height in 1..4096 && width.toLong() * height <= 4_194_304)
        require(pixels.remaining().toLong() == width.toLong() * height * 4)

        val image = widgets[id] as? NativeRiveImage ?: return false
        var bitmap = riveBitmaps[id]

        if (bitmap == null || bitmap.width != width || bitmap.height != height) {
            bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            bitmap.density = Bitmap.DENSITY_NONE
            bitmap.setPremultiplied(true)
            riveBitmaps[id] = bitmap
            image.setImageBitmap(bitmap)
        }

        bitmap.copyPixelsFromBuffer(pixels)
        image.invalidate()

        return true
    }

    /** Applies a JSON transaction, as tests and tools write them. */
    fun render(batch: JSONObject) = render(RenderBatch.fromJson(batch))

    fun render(batch: RenderBatch) {
        applying = true
        cursor = widgets.values.takeIf { explored() }?.firstOrNull { it.isAccessibilityFocused }
        try {
            for (mutation in batch.mutations) applyMutation(mutation)
            installRoot(batch.root)
            motion.commit()
            retargeted.forEach(NativeScrollView::scrollToTarget)
            updateCanvas(batch.root)
            configureEditors()
            val passedOn = passFocusOn()
            presentOverlays()
            moveFocus()
            props.accessibility.announceNews(afterFocus = passedOn || focusTarget != null)
        } finally {
            retargeted.clear()
            focusTarget = null
            cursor = null

            applying = false
        }
    }

    /**
     * A control the app turns off while it has focus, as "Next page" is on the last page, hands focus to the
     * nearest one that is on, and to one beside it before one above or below. Android would send it, and
     * TalkBack after it, to the first control on the page. Returns whether focus moved.
     */
    private fun passFocusOn(): Boolean {
        val from = props.turnedOff ?: return false
        props.turnedOff = null
        val moved = from.isFocused && nearest(from)?.requestFocus() == true
        // Not before focus has moved, or TalkBack is on its way to the first control already.
        from.isEnabled = false

        return moved
    }

    private fun nearest(from: View): View? {
        val place = from.middle()

        return generateSequence(from.parent as? ViewGroup) { it.parent as? ViewGroup }
            .mapNotNull { group ->
                group
                    .getFocusables(View.FOCUS_FORWARD)
                    .filter { it !== group && it !== from }
                    .minWithOrNull(
                        compareBy(
                            { abs(it.middle().y - place.y) >= (it.height + from.height) / 2f },
                            { it.middle().run { hypot(x - place.x, y - place.y) } },
                        ),
                    )
            }.firstOrNull()
    }

    private fun View.middle(): PointF {
        val corner = IntArray(2).also(::getLocationInWindow)

        return PointF(corner[0] + width / 2f, corner[1] + height / 2f)
    }

    /**
     * Carries out a one-shot focus request. A text field takes input focus.
     * Other views take it only outside touch mode, as with a keyboard, a
     * braille display or a remote, so TalkBack's cursor is moved to them as well.
     *
     * TalkBack follows input focus by itself, and only then does it know where to go back to when a window over
     * the page closes. Android's autofill opens one as soon as a field has focus.
     */
    private fun moveFocus() {
        val view = focusTarget?.let { widgets[it] } ?: return

        returning = null
        val hadFocus = view.isFocused

        if (!view.requestFocus()) holdFocus(view)

        if (hadFocus || !view.isFocused) {
            focusScreenReader(view)
        } else {
            view.postDelayed({ if (view.isFocused && !view.isAccessibilityFocused) focusScreenReader(view) }, FOLLOW_PAUSE)
        }
    }

    /**
     * Gives input focus to a view that nobody can press, such as the heading of a new screen, until the person
     * moves on. Outside touch mode something always has it: with the last screen gone Android would pick a
     * control, and TalkBack would leave the heading for it. The next Tab goes on from here.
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
     * Has TalkBack go back to the control a menu hung from, once that control's window has input again. In the
     * app's own window it does so itself, but in a dialog it would start from the top. Focus the app asks for
     * in the meantime wins.
     */
    private fun returnTo(anchor: View) {
        val back =
            Runnable {
                if (returning === anchor && anchor.isAttachedToWindow) focusScreenReader(anchor)

                if (returning === anchor) returning = null
            }
        returning = anchor
        val observer = anchor.viewTreeObserver
        observer.addOnWindowFocusChangeListener(
            object : ViewTreeObserver.OnWindowFocusChangeListener {
                override fun onWindowFocusChanged(hasFocus: Boolean) {
                    if (!hasFocus) return
                    anchor.viewTreeObserver.removeOnWindowFocusChangeListener(this)
                    anchor.post(back)
                }
            },
        )
    }

    private fun focusScreenReader(view: View) = view.performAccessibilityAction(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS, null)

    /**
     * Shows each open `Modal` and `Popover` and takes down each closed one,
     * once the views they hold are in place. An overlay needs a window: until
     * its place in the tree is attached to one, it stays down.
     *
     * A popover can name a widget outside itself to have focus: the field above
     * a list of suggestions, which is typed in while the list is open. A hint
     * leaves focus on the control it is about.
     */
    private fun presentOverlays() {
        if (overlayIds.isEmpty()) return

        // Lowest id first, so an overlay inside another finds the outer one already on screen.
        for (id in overlayIds.sorted()) {
            val overlay = widgets[id] as? NativeOverlayView ?: continue

            val open = overlay.state?.takeIf { it.open }
            val target = named(open?.initialFocus)
            overlay.anchor = named(open?.anchor)
            val outside = target != null && !overlay.holds(target)

            if (!overlay.present(root, leaveFocus = outside || overlay.hint) || target == null || (outside && target.hasFocus())) continue
            target.requestFocus()

            if (outside) focusScreenReader(target) else overlay.whenReady { focusScreenReader(target) }
        }
    }

    /** The widget the app gave this `id`. */
    private fun named(name: String?): View? = name?.let { names.entries.firstOrNull { it.value == name } }?.let { widgets[it.key] }

    /**
     * Asks the app to close the popover opened last that leaves focus in the
     * app's window, where Back goes. Returns whether there was one.
     */
    fun dismissPopover(): Boolean {
        val overlays = overlayIds.sorted().map { widgets[it] as? NativeOverlayView }
        val open = overlays.lastOrNull { it?.leavesFocus == true }
        open?.dismiss()

        return open != null
    }

    /** A place holder in the tree whose content Android shows in a dialog or a popup window. */
    private fun overlay(
        id: Long,
        hangs: Boolean,
    ): NativeOverlayView =
        NativeOverlayView(context, hangs) { event(id, DISMISS, "") }.apply {
            onKey = ::handleKeyEvent
            onHint = { below -> props.accessibility.announceHint(content, below) }
            onReturn = ::returnTo
            onWindowChange = {
                if (!applying && widgets[id] === this) {
                    applying = true
                    try {
                        presentOverlays()
                    } finally {
                        applying = false
                    }
                }
            }
        }

    /**
     * Applies a widget's props to the view that shows it: an overlay's style
     * goes on what it presents, not on its place in the tree.
     */
    private fun style(
        id: Long,
        view: View,
        item: WidgetProps,
        keepsText: Boolean = false,
    ) {
        if (item.name == null) names.remove(id) else names[id] = item.name

        if (view !is NativeOverlayView) {
            props.apply(view, item, keepsText = keepsText || id in edited)

            return
        }
        props.apply(view.content, item)
        view.state = item.overlay
        view.rtl = item.isRtl
        view.hint = item.aria?.role == "tooltip"
        view.styled()
    }

    /** Notes a scroll view's target when it differs from the last one it received. */
    private fun retarget(
        view: View,
        target: ScrollOffset?,
    ) {
        if (view !is NativeScrollView || view.target == target) return
        view.target = target

        if (target != null) retargeted.add(view)
    }

    /**
     * Reports where scroll views settled on the next looper turn, once per
     * view however often it moved. Android moves them while handling touches,
     * drawing, laying out, and applying a batch, where entering the guest to
     * render again is unsafe.
     */
    private fun scrolled(id: Long) {
        if (movedScrolls.add(id) && movedScrolls.size == 1) root.post(::reportScrolls)
    }

    private fun reportScrolls() {
        val moved = movedScrolls.toList()
        movedScrolls.clear()

        for (id in moved) {
            val scroll = widgets[id] as? ScrollView ?: continue
            event(id, SCROLL, "{\"x\":${scroll.scrollX / density},\"y\":${scroll.scrollY / density}}")
        }
    }

    private fun updateCanvas(id: Long?) {
        // A batch names its root only when the root changes.
        if (id != null) rootId = id
        val color =
            (rootId?.let { widgets[it] }?.background as? GradientDrawable)
                ?.color
                ?.defaultColor
                ?.takeIf { Color.alpha(it) == OPAQUE }

        if (color == canvas) return
        canvas = color
        canvasChanged(color)
    }

    private fun applyMutation(change: RenderMutation) {
        when (change) {
            is RenderMutation.Create -> {
                create(change)
            }

            is RenderMutation.UpdateProps -> {
                val view = widget(change.id)
                // A field without a value keeps what the person typed, whatever else changes.
                val keepsText = change.props.value == null && controlProps[change.id]?.value == null
                rememberControl(change.id, view, change.props)
                if (change.props.focusRequest != null) focusTarget = change.id
                motion.touch(change.id, view, change.props)
                style(change.id, view, change.props, keepsText = view is EditText && keepsText)
                retarget(view, change.props.scrollOffset)
                (view as? NativeScene3dView)?.show(change.props.scene3d)
                (view as? NativeVideoView)?.show(change.props.video)
                (view as? NativeCameraView)?.show(change.props.camera)
                (view as? NativeMapView)?.show(change.props.map)
                (view as? NativeLivePhotoView)?.show(change.props.livePhoto)
            }

            is RenderMutation.UpdateLayout -> {
                layout(change)
            }

            is RenderMutation.InsertChild -> {
                insert(change)
            }

            is RenderMutation.RemoveChild -> {
                val child = widgets[change.child] ?: return
                // An overlay off the tree has nothing to show over.
                (child as? NativeOverlayView)?.hide()
                val parent = child.parent as? ViewGroup
                // A view exiting, or inside one, stays whole until its exit ends.
                if (!motion.exiting(child) && (parent == null || !motion.exit(change.child, child, parent))) detach(child)
            }

            is RenderMutation.Delete -> {
                riveBitmaps.remove(change.id)
                controlProps.remove(change.id)
                edited.remove(change.id)
                names.remove(change.id)
                overlayIds.remove(change.id)
                editorIds.remove(change.id)
                riveIds.remove(change.id)
                if (focusTarget == change.id) focusTarget = null

                val view = widgets.remove(change.id) ?: return
                if (view is NativeRiveImage) view.setImageDrawable(null)
                if (view is NativeOverlayView) view.hide()

                if (view is NativeScene3dView) view.close()
                if (view is NativeVideoView) view.close()
                if (view is NativeCameraView) view.close()
                if (view is NativeMapView) view.close()
                if (view is NativeLivePhotoView) view.close()
                val exiting = motion.exiting(view)
                motion.forget(change.id, view)

                if (exiting) return
                motion.finishExits(view)
                detach(view)
                recycle(view)
            }
        }
    }

    /**
     * Keeps a plain container or label, by exact class, for a later create. TalkBack says nothing of a view
     * that gets its cursor back within a second, so the one that had it doesn't become the next heading.
     */
    private fun recycle(view: View) {
        if (view === cursor) return

        if (view.javaClass == NativeLabel::class.java && recycledTexts.size < RECYCLE_LIMIT) {
            recycledTexts.add(view as NativeLabel)
        } else if (view.javaClass == FrameLayout::class.java &&
            (view as FrameLayout).childCount == 0 &&
            recycledViews.size < RECYCLE_LIMIT
        ) {
            recycledViews.add(view)
        }
    }

    private fun widget(id: Long): View = checkNotNull(widgets[id])

    /**
     * A view that shows what its children draw past their frames, as CSS's
     * `overflow: visible` does: text ink outside its line box, or a stroke
     * that overhangs its drawing. Only the `clip` prop cuts it, through the
     * view's outline.
     */
    private fun container(): FrameLayout = FrameLayout(context).apply { clipChildren = false }

    private fun create(item: RenderMutation.Create) {
        val id = item.id
        val widget =
            when (val kind = item.kind) {
                "view", "View", "form", "Form", "hidden_input", "HiddenInput", "file_input", "FileInput" -> {
                    recycledViews.removeLastOrNull() ?: container()
                }

                "color_picker", "ColorPicker" -> {
                    NativeColorButton(context) { value ->
                        if (!applying) {
                            event(id, CHANGE, value)
                            restoreControl(id, widget(id))
                        }
                    }
                }

                "select", "Select" -> {
                    NativeSelectSpinner(context) { value ->
                        if (!applying) {
                            event(id, 1, value)
                            restoreControl(id, widget(id))
                        }
                    }
                }

                "text", "text_run", "Text", "TextRun", "rich_text", "RichText" -> {
                    recycledTexts.removeLastOrNull() ?: NativeLabel(context)
                }

                "button", "Button" -> {
                    PressButton(context) { pressed -> event(id, if (pressed) PRESS_IN else PRESS_OUT, "") }.apply {
                        setPadding(0, 0, 0, 0)
                        // Material buttons upper-case their label; the shared
                        // tree's text is shown as written on every platform.
                        isAllCaps = false
                        setOnClickListener { event(id, 0, "") }
                        setOnFocusChangeListener { _, focused -> focusChanged(id, focused) }
                    }
                }

                "pressable", "Pressable" -> {
                    PressFrame(context) { pressed -> event(id, if (pressed) PRESS_IN else PRESS_OUT, "") }.apply {
                        isClickable = true
                        clipChildren = false
                        setOnClickListener { event(id, 0, "") }
                        setOnFocusChangeListener { _, focused -> focusChanged(id, focused) }
                    }
                }

                "switch", "Switch" -> {
                    toggle(id, Switch(context))
                }

                "checkbox", "Checkbox" -> {
                    toggle(id, NativeCheckBox(context))
                }

                "radio", "Radio" -> {
                    toggle(id, RadioButton(context))
                }

                "slider", "Slider" -> {
                    NativeSlider(context).apply {
                        setOnSeekBarChangeListener(
                            object : SeekBar.OnSeekBarChangeListener {
                                override fun onProgressChanged(
                                    bar: SeekBar,
                                    progress: Int,
                                    fromUser: Boolean,
                                ) {
                                    if (fromUser && !applying && isEnabled) {
                                        val value = proposedValue(progress)
                                        restoreControl(id, this@apply)
                                        event(id, 7, "{\"value\":$value}")
                                    }
                                }

                                override fun onStartTrackingTouch(bar: SeekBar) {}

                                override fun onStopTrackingTouch(bar: SeekBar) {}
                            },
                        )
                    }
                }

                "linear_progress_indicator", "LinearProgressIndicator" -> {
                    ProgressBar(context, null, android.R.attr.progressBarStyleHorizontal)
                }

                "activity_indicator", "ActivityIndicator" -> {
                    ProgressBar(context)
                }

                "text_input", "TextInput" -> {
                    textInput(id, secure = false)
                }

                "number_input", "NumberInput" -> {
                    textInput(id, secure = false, NativeNumberField(context))
                }

                "password_input", "PasswordInput" -> {
                    textInput(id, secure = true)
                }

                "text_area", "TextArea" -> {
                    textArea(id)
                }

                "scroll_view", "ScrollView" -> {
                    NativeScrollView(context).apply {
                        addView(container())
                        setOnScrollChangeListener { _: View, _: Int, _: Int, _: Int, _: Int ->
                            onRiveViewportChange?.invoke()
                            scrolled(id)
                        }
                    }
                }

                "image", "Image" -> {
                    ImageView(context)
                }

                "vector", "Vector" -> {
                    NativeVectorView(context)
                }

                "rive", "Rive" -> {
                    NativeRiveImage(context)
                }

                "scene3d", "Scene3d" -> {
                    NativeScene3dView(context)
                }

                "video", "Video" -> {
                    NativeVideoView(context)
                }

                "camera", "Camera" -> {
                    NativeCameraView(context)
                }

                "map", "Map" -> {
                    NativeMapView(context)
                }

                "live_photo", "LivePhoto" -> {
                    NativeLivePhotoView(context)
                }

                "modal", "Modal" -> {
                    overlay(id, hangs = false)
                }

                "popover", "Popover" -> {
                    overlay(id, hangs = true)
                }

                "canvist_editor", "CanvistEditor", "canvas", "Canvas" -> {
                    // Holds the surface's layout frame on Android.
                    FrameLayout(context)
                }

                else -> {
                    // GTK draws an unknown or custom kind as an empty container.
                    // Stopping the tree here took the whole activity down.
                    container()
                }
            }
        widget.tag = id
        props.accessibility.adopt(widget)
        widgets[id] = widget
        if (widget is NativeOverlayView) overlayIds.add(id)
        if (widget is EditText) editorIds.add(id)
        if (widget is NativeRiveImage) riveIds.add(id)
        rememberControl(id, widget, item.props)
        if (item.props.focusRequest != null) focusTarget = id
        motion.touch(id, widget, item.props, isNew = true)
        style(id, widget, item.props)
        retarget(widget, item.props.scrollOffset)

        (widget as? NativeScene3dView)?.show(item.props.scene3d)
        (widget as? NativeVideoView)?.show(item.props.video)
        (widget as? NativeCameraView)?.show(item.props.camera)
        (widget as? NativeMapView)?.show(item.props.map)
        (widget as? NativeLivePhotoView)?.show(item.props.livePhoto)
    }

    private fun rememberControl(
        id: Long,
        view: View,
        value: WidgetProps,
    ) {
        if (view is CompoundButton || view is NativeSlider || view is EditText || view is NativeSelectSpinner ||
            view is NativeColorButton
        ) {
            controlProps[id] = value
        }
    }

    // Events are proposals. A guest may reject them without sending another prop update.
    private fun restoreControl(
        id: Long,
        view: View,
    ) {
        val value = controlProps[id] ?: return
        applying = true
        try {
            props.apply(view, value)
        } finally {
            applying = false
        }
    }

    /**
     * Sends what a person typed. The guest may refuse or rewrite it, so once it has answered, the
     * field shows the guest's value. Until then the field keeps the typed text: putting the last
     * value back at once would undo each letter and move the cursor.
     */
    private fun edit(
        id: Long,
        text: String,
    ) {
        if (answersLater) edited.add(id)
        event(id, CHANGE, text)
        if (!answersLater) restoreText(id)
    }

    /** Gives every edited field the guest's value, once the guest has answered every event it was sent. */
    fun settleEdits() {
        if (edited.isEmpty()) return
        val fields = edited.toList()
        edited.clear()
        fields.forEach(::restoreText)
    }

    /** A field without a value belongs to the person typing in it. */
    private fun restoreText(id: Long) {
        val field = widgets[id] as? EditText ?: return
        if (controlProps[id]?.value != null) restoreControl(id, field)
    }

    private fun configureEditors() {
        if (editorIds.isEmpty()) return
        val editors = mutableListOf<EditText>()

        fun visit(view: View) {
            if (!view.isEnabled || view.visibility != View.VISIBLE) return
            if (view is EditText) editors.add(view)

            if (view is ViewGroup) for (index in 0 until view.childCount) visit(view.getChildAt(index))
        }
        visit(root)
        editors.forEachIndexed { index, editor ->
            val next = editors.getOrNull(index + 1)
            // A text area's return key adds a line, so it names no action.
            if (editor is NativeTextArea) return@forEachIndexed
            editor.nextFocusForwardId = next?.id ?: View.NO_ID

            if (nodeOf(editor)?.let(controlProps::get)?.submitLabel == null) {
                editor.imeOptions = if (next == null) EditorInfo.IME_ACTION_DONE else EditorInfo.IME_ACTION_NEXT
            }
        }
    }

    private fun toggle(
        id: Long,
        control: CompoundButton,
    ): CompoundButton {
        control.setPadding(0, 0, 0, 0)
        control.minimumWidth = 0
        control.minimumHeight = 0
        val original = control.buttonDrawable

        if (control !is Switch && original != null) {
            // Android's themed glyph can be wider than Yoga's 20dp checkbox/radio frame.
            // Let the native stateful drawable scale into that frame rather than clipping it.
            control.buttonDrawable =
                object : android.graphics.drawable.InsetDrawable(original, 0) {
                    private fun extent(): Int =
                        minOf(
                            original.intrinsicWidth,
                            control.width.takeIf { it > 0 } ?: original.intrinsicWidth,
                            control.height.takeIf { it > 0 } ?: original.intrinsicHeight,
                        )

                    override fun getIntrinsicWidth(): Int = extent()

                    override fun getIntrinsicHeight(): Int = extent()
                }
        }

        control.setOnCheckedChangeListener { _, checked ->

            if (!applying && control.isEnabled && (control !is RadioButton || checked)) {
                restoreControl(id, control)
                // A half-ticked box shows nothing of its own state, which a press changes.
                val proposed = if ((control as? NativeCheckBox)?.mixed == true) controlProps[id]?.checked != true else checked
                event(id, 6, "{\"checked\":$proposed}")
            }
        }

        return control
    }

    /** A secure field masks its text, and the keyboard neither suggests nor learns it. */
    private fun textInput(
        id: Long,
        secure: Boolean,
        input: EditText = EditText(context),
    ): EditText {
        input.id = View.generateViewId()
        input.isSingleLine = true
        // Layout decides how tall a field is, and the theme's own space could cut its text off.
        input.setPadding(input.paddingLeft, 0, input.paddingRight, 0)
        // After single-line mode, which would replace the password masking.
        if (secure) {
            input.inputType =
                InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        }

        input.addTextChangedListener(InputWatcher({ applying }) { text -> edit(id, text) })
        input.imeOptions = EditorInfo.IME_ACTION_DONE
        input.setOnEditorActionListener { _, action, key ->
            // From Android 15 on, a key comes with the field's own action, both as it goes down and as it comes up.
            // Consume the down as well: EditText otherwise performs its own focus search first.
            if (key?.action == KeyEvent.ACTION_DOWN) return@setOnEditorActionListener true
            val enter = key != null
            val requested = if (enter) input.imeOptions and EditorInfo.IME_MASK_ACTION else action
            when (requested) {
                EditorInfo.IME_ACTION_NEXT -> {
                    root.findViewById<EditText>(input.nextFocusForwardId)?.requestFocus() == true
                }

                EditorInfo.IME_ACTION_DONE, EditorInfo.IME_ACTION_GO, EditorInfo.IME_ACTION_SEND, EditorInfo.IME_ACTION_SEARCH -> {
                    // A keyboard with keys goes on from the field, and TalkBack stays on it: it would follow focus
                    // to the root, and read out all of it.
                    if (enter || explored()) hideKeyboard(input) else dismissEditor(root, input)
                    event(id, SUBMIT, input.text.toString())
                    true
                }

                else -> {
                    false
                }
            }
        }

        input.setOnFocusChangeListener { _, focused -> focusChanged(id, focused) }

        return input
    }

    /** Several lines of text: Enter adds a line, the text wraps, and the field scrolls its own content. */
    private fun textArea(id: Long): EditText {
        val input = NativeTextArea(context)
        input.id = View.generateViewId()
        input.isSingleLine = false
        input.inputType = NativeTextArea.INPUT_TYPE
        input.imeOptions = EditorInfo.IME_FLAG_NO_ENTER_ACTION
        input.setHorizontallyScrolling(false)
        input.isVerticalScrollBarEnabled = true
        input.addTextChangedListener(InputWatcher({ applying }) { text -> edit(id, text) })
        input.setOnFocusChangeListener { _, focused -> focusChanged(id, focused) }

        return input
    }

    /**
     * Snap each frame outward to whole pixels. Truncating the size dropped up
     * to a pixel, so text measured to fit its line wrapped its last word.
     */
    private fun layout(item: RenderMutation.UpdateLayout) {
        val x = item.x * density
        val y = item.y * density
        val left = floor(x).toInt()
        val top = floor(y).toInt()
        val width = ceil(x + item.width * density).toInt() - left
        val height = ceil(y + item.height * density).toInt() - top
        val view = widget(item.id)

        // Android places an overlay's window, so its frame is kept, not applied.
        if (view is NativeOverlayView) {
            view.place(left, top, width, height)

            return
        }
        val params = view.layoutParams as? FrameLayout.LayoutParams

        // The stroke scale uses this continuous size. The view's pixel box is
        // the outward snap below, which at 420 dpi turns a 10dp edge into 27px
        // and stretches a drawing-scaled stroke past the layout size.
        if (view is NativeVectorView) {
            view.setLayoutSize((item.width * density).toFloat(), (item.height * density).toFloat())
        }

        // Assigning params requests a layout pass, so an unchanged frame keeps them.
        if (params != null &&
            params.width == width &&
            params.height == height &&
            params.leftMargin == left &&
            params.topMargin == top &&
            params.gravity == FROM_THE_LEFT
        ) {
            return
        }
        view.layoutParams =
            (params ?: FrameLayout.LayoutParams(width, height)).apply {
                this.width = width
                this.height = height
                gravity = FROM_THE_LEFT
                leftMargin = left
                topMargin = top
            }
        motion.touch(item.id, view, null)
    }

    private fun insert(item: RenderMutation.InsertChild) {
        val parent = widget(item.parent) as ViewGroup
        val container =
            when (parent) {
                is ScrollView -> parent.getChildAt(0) as ViewGroup
                is NativeOverlayView -> parent.content
                else -> parent
            }
        val child = widget(item.child)
        motion.cancelExit(child)
        detach(child)
        container.addView(child, item.index.coerceAtMost(container.childCount))
    }

    private fun detach(child: View?) {
        (child?.parent as? ViewGroup)?.removeView(child)
    }

    private fun installRoot(id: Long?) {
        if (id == null) return
        val child = widget(id)

        if (child.parent === root) return
        detach(child)
        // Below the DevTools overlay, which stays on top.
        root.addView(child, devtools?.let(root::indexOfChild) ?: -1)
    }

    /**
     * Reports that a widget gained or lost focus. The app moves focus while a
     * batch is applied, and hears of that once it has been.
     */
    private fun focusChanged(
        id: Long,
        focused: Boolean,
    ) {
        val kind = if (focused) FOCUS else BLUR

        if (applying) root.post { if (id in widgets) event(id, kind, "") } else event(id, kind, "")
    }

    /**
     * Offers a key press to the app before the view with focus acts on it, and
     * returns whether the app took it. The press goes to the widget with focus
     * in [container], the app's view or what an overlay shows in a window of
     * its own, and otherwise to the overlay or the root.
     */
    fun handleKeyEvent(
        container: ViewGroup,
        keyEvent: KeyEvent,
    ): Boolean {
        // The app has the whole press: the view does not see its release either.
        if (keyEvent.action == KeyEvent.ACTION_UP) return takenKeys.remove(keyEvent.keyCode)
        takenKeys.remove(keyEvent.keyCode)

        if (applying || keyEvent.action != KeyEvent.ACTION_DOWN) return false
        val name = keyName(keyEvent) ?: return false
        val focused = container.findFocus()
        val target = focusedNode(focused) ?: (container as? NativeOverlayContent)?.let { nodeOf(it.owner) } ?: rootId ?: return false
        val typing = focused is EditText && name.length == 1 && !keyEvent.isCtrlPressed && !keyEvent.isMetaPressed
        val press =
            JSONObject()
                .put("key", name)
                .put("ctrl", keyEvent.isCtrlPressed)
                .put("alt", keyEvent.isAltPressed)
                .put("shift", keyEvent.isShiftPressed)
                .put("meta", keyEvent.isMetaPressed)
        val taken = key(target, press.toString(), typing)

        if (taken) takenKeys.add(keyEvent.keyCode)

        return taken
    }

    private fun focusedNode(focused: View?): Long? {
        var current = focused

        while (current != null) {
            nodeOf(current)?.let { return it }
            current = current.parent as? View
        }

        return null
    }

    private companion object {
        /** Enough for a screen of a few thousand views; beyond it, views go. */
        const val RECYCLE_LIMIT = 4096
        const val OPAQUE = 255

        /** Whichever way the text runs: layout has already mirrored a right-to-left page. */
        const val FROM_THE_LEFT = Gravity.TOP or Gravity.LEFT
        const val CHANGE = 1
        const val SUBMIT = 2
        const val FOCUS = 3
        const val BLUR = 4
        const val SCROLL = 5
        const val PRESS_IN = 8
        const val PRESS_OUT = 9

        /** In milliseconds. After this TalkBack hasn't followed focus. Shorter than [NativeAccessibility.FOCUS_PAUSE]. */
        const val FOLLOW_PAUSE = 300L
        const val DISMISS = 10

        fun keyName(keyEvent: KeyEvent): String? =
            when (keyEvent.keyCode) {
                KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER, KeyEvent.KEYCODE_DPAD_CENTER -> {
                    "Enter"
                }

                KeyEvent.KEYCODE_ESCAPE -> {
                    "Escape"
                }

                KeyEvent.KEYCODE_TAB -> {
                    "Tab"
                }

                KeyEvent.KEYCODE_DEL -> {
                    "Backspace"
                }

                KeyEvent.KEYCODE_FORWARD_DEL -> {
                    "Delete"
                }

                KeyEvent.KEYCODE_DPAD_UP -> {
                    "ArrowUp"
                }

                KeyEvent.KEYCODE_DPAD_DOWN -> {
                    "ArrowDown"
                }

                KeyEvent.KEYCODE_DPAD_LEFT -> {
                    "ArrowLeft"
                }

                KeyEvent.KEYCODE_DPAD_RIGHT -> {
                    "ArrowRight"
                }

                KeyEvent.KEYCODE_MOVE_HOME -> {
                    "Home"
                }

                KeyEvent.KEYCODE_MOVE_END -> {
                    "End"
                }

                KeyEvent.KEYCODE_PAGE_UP -> {
                    "PageUp"
                }

                KeyEvent.KEYCODE_PAGE_DOWN -> {
                    "PageDown"
                }

                KeyEvent.KEYCODE_SPACE -> {
                    " "
                }

                in KeyEvent.KEYCODE_F1..KeyEvent.KEYCODE_F12 -> {
                    "F${keyEvent.keyCode - KeyEvent.KEYCODE_F1 + 1}"
                }

                else -> {
                    val code = keyEvent.getUnicodeChar(keyEvent.metaState and KeyEvent.META_SHIFT_MASK)
                    if (code > 0) code.toChar().toString() else null
                }
            }
    }
}

/**
 * A vertical scroll view that scrolls to its target once its content is laid
 * out. `ScrollView` keeps an offset inside its content's current size, so a
 * target that arrives with new content waits for the layout pass that sizes it.
 */
internal class NativeScrollView(
    context: Context,
) : ScrollView(context) {
    /** The last target the renderer received. */
    var target: ScrollOffset? = null
    private var pending: ScrollOffset? = null

    init {
        clipChildren = false
    }

    /** Nothing around or inside the viewport clips, so it clips its own content. */
    override fun onSizeChanged(
        width: Int,
        height: Int,
        previousWidth: Int,
        previousHeight: Int,
    ) {
        super.onSizeChanged(width, height, previousWidth, previousHeight)
        clipBounds = Rect(0, 0, width, height)
    }

    fun scrollToTarget() {
        pending = target

        if (isLaidOut && !isLayoutRequested) scrollToPending()
    }

    override fun onLayout(
        changed: Boolean,
        left: Int,
        top: Int,
        right: Int,
        bottom: Int,
    ) {
        super.onLayout(changed, left, top, right, bottom)
        scrollToPending()
    }

    private fun scrollToPending() {
        val target = pending ?: return
        pending = null
        val density = resources.displayMetrics.density
        val x = (target.x * density).roundToInt()
        val y = (target.y * density).roundToInt()

        if (target.animated) smoothScrollTo(x, y) else scrollTo(x, y)
    }
}

/** The shared tree's text. Its ink is not clipped to its frame; see [NativeTextLayout.draw]. */
internal class NativeLabel(
    context: Context,
) : TextView(context) {
    override fun onDraw(canvas: Canvas) {
        if (!NativeTextLayout.draw(this, canvas)) super.onDraw(canvas)
    }

    override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(info)

        if (NativeAccessibility.standsAlone(this)) info.isScreenReaderFocusable = true
    }
}

/** Reports the pressed state Android draws a button's ripple from. */
internal class PressButton(
    context: Context,
    private val pressedChanged: (Boolean) -> Unit,
) : Button(context) {
    /** The theme's borderless ripple, shown while the button draws no paint of its own. */
    val ripple: Drawable? =
        TypedValue().let { value ->

            if (context.theme.resolveAttribute(android.R.attr.selectableItemBackground, value, true)) {
                context.getDrawable(value.resourceId)
            } else {
                null
            }
        }

    override fun setPressed(pressed: Boolean) {
        val changed = pressed != isPressed
        super.setPressed(pressed)

        if (changed) pressedChanged(pressed)
    }

    override fun onDraw(canvas: Canvas) {
        if (!NativeTextLayout.draw(this, canvas)) super.onDraw(canvas)
    }
}

/** A multi-line field. The type tells the renderer to keep Enter for a new line. */
internal class NativeTextArea(
    context: Context,
) : EditText(context) {
    companion object {
        const val INPUT_TYPE =
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
    }
}

/** A field for a number. The type tells the renderer to ask for the keyboard with digits. */
internal class NativeNumberField(
    context: Context,
) : EditText(context) {
    companion object {
        const val INPUT_TYPE =
            InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_DECIMAL or InputType.TYPE_NUMBER_FLAG_SIGNED
    }
}

/** A clickable container reporting the pressed state Android keeps while it is held. */
internal class PressFrame(
    context: Context,
    private val pressedChanged: (Boolean) -> Unit,
) : FrameLayout(context) {
    override fun setPressed(pressed: Boolean) {
        val changed = pressed != isPressed
        super.setPressed(pressed)

        if (changed) pressedChanged(pressed)
    }

    /** TalkBack reads it as the button it is, unless its ARIA role says otherwise. */
    override fun getAccessibilityClassName(): CharSequence = Button::class.java.name
}

private class InputWatcher(
    private val isApplying: () -> Boolean,
    private val edited: (String) -> Unit,
) : TextWatcher {
    override fun beforeTextChanged(
        text: CharSequence?,
        start: Int,
        count: Int,
        after: Int,
    ) {}

    override fun afterTextChanged(text: Editable?) {}

    override fun onTextChanged(
        text: CharSequence?,
        start: Int,
        before: Int,
        count: Int,
    ) {
        if (!isApplying()) edited(text?.toString() ?: "")
    }
}

/** The list a `Select` opens. Only the app changes what is chosen: a choice is a proposal. */
internal class NativeSelectSpinner(
    context: Context,
    private val onSelect: (String) -> Unit,
) : android.widget.Spinner(context) {
    /** One line of the list: an option, the heading of a group, or the placeholder. */
    private data class Row(
        val label: String,
        val option: SelectOption? = null,
        val heading: Boolean = false,
    )

    /** Marks words with the language the control is in. The list has a window of its own, outside the page. */
    var spoken: (CharSequence) -> CharSequence? = { it }
    private var rows: List<Row> = emptyList()
    private var color: Int? = null

    /** The line that shows the app's own value. */
    private var chosen = INVALID_POSITION

    /** Whether the list is opening, so that TalkBack starts at the chosen line. */
    private var opens = false

    override fun performClick(): Boolean {
        opens = true

        return super.performClick()
    }

    /** Android reports the option the app shows as a choice, and TalkBack says it on opening the page. */
    override fun sendAccessibilityEvent(eventType: Int) {
        if (eventType != android.view.accessibility.AccessibilityEvent.TYPE_VIEW_SELECTED) super.sendAccessibilityEvent(eventType)
    }

    /**
     * A choice in the list, which Android makes with this call. Its selection event comes a moment later, and
     * is lost when the app draws again in between.
     */
    override fun setSelection(position: Int) {
        val option = rows.getOrNull(position)?.option ?: return
        if (option.disabled || position == chosen) return
        super.setSelection(position)
        onSelect(option.value)
    }

    fun applyOptions(props: WidgetProps) {
        val options = props.selectOptions ?: emptyList()
        val value = props.value ?: ""
        val next =
            buildList {
                // Without a line for it, Android would show the first option as if the app had chosen it.
                if (options.none { it.value == value }) add(Row(props.placeholder ?: ""))
                options.forEachIndexed { index, option ->
                    val group = option.group
                    if (group != null && group != options.getOrNull(index - 1)?.group) add(Row(group, heading = true))
                    add(Row(option.label, option))
                }
            }
        val textColor = props.color?.let(NativeWidgetColor::argb)
        chosen = next.indexOfFirst { it.option?.value == value }.coerceAtLeast(0)

        if (next != rows || textColor != color || adapter == null) {
            rows = next
            color = textColor
            adapter = Rows()
        }

        if (selectedItemPosition != chosen) setSelection(chosen, false)

        // The name the app gives the control stands in for what it shows, so that is said beside it.
        if (android.os.Build.VERSION.SDK_INT >= 30) stateDescription = shown()
    }

    private fun shown() = rows.getOrNull(chosen)?.label?.takeIf { it.isNotEmpty() }

    override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(info)

        if (android.os.Build.VERSION.SDK_INT < 30) {
            info.contentDescription = listOfNotNull(info.contentDescription, shown()).joinToString(", ")
        }
    }

    private inner class Rows :
        android.widget.ArrayAdapter<String>(
            context,
            android.R.layout.simple_spinner_dropdown_item,
            rows.map(Row::label),
        ) {
        override fun areAllItemsEnabled() = false

        override fun isEnabled(position: Int) = rows[position].option?.disabled == false

        override fun getView(
            position: Int,
            convertView: View?,
            parent: ViewGroup,
        ): View = super.getView(position, convertView, parent).also { view -> color?.let { (view as? TextView)?.setTextColor(it) } }

        /** Heavier in the font the theme gives the line. */
        private fun bold(words: CharSequence) =
            SpannableString(words).apply { setSpan(StyleSpan(Typeface.BOLD), 0, length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE) }

        override fun getDropDownView(
            position: Int,
            convertView: View?,
            parent: ViewGroup,
        ): View {
            // A line used for a heading before is made anew rather than put back.
            val view = super.getDropDownView(position, null, parent)
            view.isEnabled = isEnabled(position)
            (view as? TextView)?.run { text = spoken(text) }

            if (rows[position].heading) {
                (view as? TextView)?.run { text = bold(text) }
                if (android.os.Build.VERSION.SDK_INT >= 28) view.isAccessibilityHeading = true
            } else if (rows[position].option != null) {
                // The theme's own lines do not show which of them is chosen.
                (view as? android.widget.CheckedTextView)?.checkMarkDrawable = mark()
            }

            if (position == chosen && opens) startAt(view)

            return view
        }

        private fun mark(): android.graphics.drawable.Drawable? {
            val style = context.obtainStyledAttributes(intArrayOf(android.R.attr.listChoiceIndicatorSingle))

            return style.getDrawable(0).also { style.recycle() }
        }
    }

    /**
     * Moves TalkBack to a line once the window of the list takes input, which TalkBack waits for as well. Android
     * also makes lines only to measure them, and those never get into a window.
     */
    private fun startAt(line: View) {
        line.addOnAttachStateChangeListener(
            object : View.OnAttachStateChangeListener {
                override fun onViewAttachedToWindow(view: View) {
                    view.removeOnAttachStateChangeListener(this)

                    if (!opens) return
                    opens = false
                    view.viewTreeObserver.addOnWindowFocusChangeListener { focused ->
                        if (focused) view.post { view.performAccessibilityAction(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS, null) }
                    }
                }

                override fun onViewDetachedFromWindow(view: View) = Unit
            },
        )
    }
}

/**
 * Draws a `Vector`, remapping its outlines onto the frame only when its drawing or size changes.
 *
 * Remapping builds each frame outline, stroke width and dash effect once, so drawing allocates nothing.
 */
internal class NativeVectorView(
    context: Context,
) : View(context) {
    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }

    var drawing: NativeVectorDrawing? = null
        set(value) {
            if (value == field) return
            field = value
            remap()
        }

    /** The layout frame in continuous pixels, before it is snapped to whole pixels. */
    private var layoutWidth = 0f
    private var layoutHeight = 0f

    fun setLayoutSize(
        width: Float,
        height: Float,
    ) {
        if (layoutWidth == width && layoutHeight == height) return
        layoutWidth = width
        layoutHeight = height
        if (this.width > 0 || this.height > 0) remap()
    }

    /** Each path mapped onto the current frame in pixels, in painting order. */
    var frames: List<NativeVectorFrame> = emptyList()
        private set

    override fun onSizeChanged(
        width: Int,
        height: Int,
        oldWidth: Int,
        oldHeight: Int,
    ) {
        super.onSizeChanged(width, height, oldWidth, oldHeight)
        remap()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)

        for (index in frames.indices) {
            val frame = frames[index]
            val fill = frame.path.fill

            if (fill != null) {
                fillPaint.color = fill
                canvas.drawPath(frame.outline, fillPaint)
            }

            val stroke = frame.path.stroke ?: continue
            strokePaint.color = stroke.color
            strokePaint.strokeWidth = frame.strokeWidth
            strokePaint.strokeCap = stroke.cap
            strokePaint.strokeJoin = stroke.join
            strokePaint.strokeMiter = stroke.miterLimit
            strokePaint.pathEffect = frame.dashes
            canvas.drawPath(frame.outline, strokePaint)
        }
    }

    override fun getAccessibilityClassName(): CharSequence = ImageView::class.java.name

    /**
     * Maps points before stroking, then sizes each stroke in pixels: by the display density when it is
     * fixed, and by the drawing's own scale when it scales.
     */
    private fun remap() {
        val drawing = drawing
        frames =
            if (drawing == null) {
                emptyList()
            } else {
                val matrix = drawing.matrix(width.toFloat(), height.toFloat())
                val density = resources.displayMetrics.density
                // Stroke widths follow the layout frame, not the snapped view.
                // mapRadius of a scale is sqrt(|scaleX * scaleY|).
                val strokeMatrix =
                    if (layoutWidth > 0f && layoutHeight > 0f) {
                        drawing.matrix(layoutWidth, layoutHeight)
                    } else {
                        matrix
                    }
                val drawingScale = strokeMatrix.mapRadius(1f)

                drawing.paths.map { path ->

                    NativeVectorFrame.map(path, matrix, if (path.stroke?.scalesWithDrawing == true) drawingScale else density)
                }
            }

        invalidate()
    }
}

/** One path mapped onto a view's frame, with its stroke sized in pixels. */
internal class NativeVectorFrame(
    val path: NativeVectorPath,
    /** The outline in pixels, with the path's fill rule. */
    val outline: Path,
    /** The stroke width in pixels; zero when the path has no stroke. */
    val strokeWidth: Float,
    /** The dash pattern in pixels; null for a solid or unstroked path. */
    val dashes: DashPathEffect?,
) {
    companion object {
        /** Maps [path] through [matrix], sizing its stroke at [scale] pixels per stroke unit. */
        fun map(
            path: NativeVectorPath,
            matrix: Matrix,
            scale: Float,
        ): NativeVectorFrame {
            val outline = Path()
            path.outline.transform(matrix, outline)
            outline.fillType = path.fillType

            val stroke = path.stroke ?: return NativeVectorFrame(path, outline, 0f, null)
            val intervals = FloatArray(stroke.dashes.size) { stroke.dashes[it] * scale }
            // A collapsed frame scales every dash to zero, which is no pattern at all.
            val dashes = if (intervals.any { it > 0f }) DashPathEffect(intervals, stroke.dashOffset * scale) else null

            return NativeVectorFrame(path, outline, stroke.width * scale, dashes)
        }
    }
}

/** An element a review outlines, with a few words about it, as the runtime places it. */
private class NativeOutline(
    val node: Long,
    val anchor: Long,
    val frame: FloatArray,
    val label: String,
    val color: Int,
) {
    companion object {
        fun read(outlines: JSONArray?): List<NativeOutline> =
            List(outlines?.length() ?: 0) { index ->
                val outline = outlines!!.getJSONObject(index)
                NativeOutline(
                    outline.getLong("node"),
                    outline.getLong("anchor"),
                    FloatArray(FRAME.size) { outline.getDouble(FRAME[it]).toFloat() },
                    outline.getString("label"),
                    COLORS[outline.getString("tone")] ?: LOOK,
                )
            }

        private val FRAME = arrayOf("left", "top", "width", "height")
        private const val LOOK = 0xFFC2410C.toInt()
        private val COLORS =
            mapOf(
                "look" to LOOK,
                "added" to 0xFF15803D.toInt(),
                "removed" to 0xFFB91C1C.toInt(),
                "changed" to 0xFF1D4ED8.toInt(),
            )
    }
}

/**
 * Lies over everything the renderer draws: it outlines the node the DevTools
 * hub highlights and the elements a review points out, as the web agent does,
 * and while the hub picks a node it takes the next tap instead of the app.
 * Otherwise no touch reaches it.
 *
 * The highlight changes on the runtime's reporting thread, so the overlay
 * reads it ten times a second, the rate the runtime reports layout at,
 * rather than having that thread call into the JVM. What the hub says in a
 * panel comes along, and goes to [onPanel].
 */
internal class NativeDevtoolsOverlay(
    context: Context,
    private val widget: (Long) -> View?,
    private val node: (View) -> Long?,
    private val density: () -> Float,
    private val onPanel: (NativePanel?) -> Unit,
) : View(context) {
    private val ids = LongArray(2)
    private val frame = FloatArray(4)
    private val location = IntArray(2)
    private val origin = IntArray(2)
    private val outline = RectF()
    private var shown = false

    /** What a review outlines, and where in this view. Empty for one that is off the screen. */
    private var marks: List<Pair<NativeOutline, RectF>> = emptyList()
    private val box = RectF()
    private val mark = Paint(Paint.ANTI_ALIAS_FLAG)
    private val words =

        TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.WHITE
            isFakeBoldText = true
        }
    private val fill = Paint().apply { color = FILL }
    private val stroke =

        Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = STROKE
            style = Paint.Style.STROKE
        }
    private val poll =
        object : Runnable {
            override fun run() {
                refresh()
                postDelayed(this, INTERVAL_MS)
            }
        }

    init {
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        setWillNotDraw(false)
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        post(poll)
    }

    override fun onDetachedFromWindow() {
        removeCallbacks(poll)
        super.onDetachedFromWindow()
    }

    /** Moves the outlines over their elements, wherever their views have scrolled to, or hides them. */
    fun refresh() {
        val drawing =
            NativeDevtools.overlay()?.takeIf { it.isNotEmpty() }?.let { JSONObject(String(it, Charsets.UTF_8)) }
        onPanel(drawing?.optJSONObject("panel")?.let(NativePanel::read))
        val placed = NativeDevtools.highlight(ids, frame) && place(ids[0], ids[1], frame, outline)
        val outlines =
            NativeOutline.read(drawing?.optJSONArray("outlines")).map { mark ->
                val rect = RectF()
                if (!place(mark.node, mark.anchor, mark.frame, rect) || !isOnScreen(rect, mark.anchor)) rect.setEmpty()
                mark to rect
            }

        if (placed || shown || outlines.isNotEmpty() || marks.isNotEmpty()) invalidate()
        shown = placed
        marks = outlines
    }

    /**
     * Whether the scroll views around [id] show some of [rect], so that an
     * element scrolled away isn't outlined over a header or a tab bar.
     */
    private fun isOnScreen(
        rect: RectF,
        id: Long,
    ): Boolean {
        var view = widget(id)

        while (view != null && view !== parent) {
            if (view is ScrollView || view is HorizontalScrollView) {
                view.getLocationInWindow(location)
                val left = (location[0] - origin[0]).toFloat()
                val top = (location[1] - origin[1]).toFloat()

                if (!rect.intersects(left, top, left + view.width, top + view.height)) return false
            }

            view = view.parent as? View
        }

        return rect.intersects(0f, 0f, width.toFloat(), height.toFloat())
    }

    /** Sets [outline] to a node's place in this view's pixels; false when the anchor is not on screen. */
    private fun place(
        node: Long,
        anchorId: Long,
        frame: FloatArray,
        outline: RectF,
    ): Boolean {
        val anchor = widget(anchorId)?.takeIf { it.isAttachedToWindow } ?: return false
        getLocationInWindow(origin)

        if (node == anchorId) {
            anchor.getLocationInWindow(location)
            val left = (location[0] - origin[0]).toFloat()
            val top = (location[1] - origin[1]).toFloat()
            outline.set(left, top, left + anchor.width, top + anchor.height)
        } else {
            content(anchor).getLocationInWindow(location)
            val scale = density()

            val left = location[0] - origin[0] + frame[0] * scale
            val top = location[1] - origin[1] + frame[1] * scale
            outline.set(left, top, left + frame[2] * scale, top + frame[3] * scale)
        }

        return true
    }

    override fun onDraw(canvas: Canvas) {
        marks.forEach { (outline, rect) -> if (!rect.isEmpty) draw(canvas, outline, rect) }

        if (!shown) return
        val width = 2 * density()
        stroke.strokeWidth = width
        canvas.drawRect(outline, fill)
        // A stroke is centred on its path; this one lies just outside the frame.
        val half = width / 2
        canvas.drawRect(outline.left - half, outline.top - half, outline.right + half, outline.bottom + half, stroke)
    }

    /**
     * Draws a review's outline around [rect]. Its words sit on the top edge, at
     * the end where there is mostly no text, or inside it at the top of the
     * screen. They can be wider than a small element, but stay on the screen.
     */
    private fun draw(
        canvas: Canvas,
        outline: NativeOutline,
        rect: RectF,
    ) {
        val unit = density()
        box.set(rect.left - 2 * unit, rect.top - 2 * unit, rect.right + 2 * unit, rect.bottom + 2 * unit)
        mark.color = outline.color
        mark.alpha = FILL_ALPHA
        mark.style = Paint.Style.FILL
        canvas.drawRoundRect(box, 5 * unit, 5 * unit, mark)
        mark.color = outline.color
        mark.style = Paint.Style.STROKE
        mark.strokeWidth = 2 * unit
        canvas.drawRoundRect(box, 5 * unit, 5 * unit, mark)

        if (outline.label.isEmpty()) return
        words.textSize = 11 * unit
        val text = TextUtils.ellipsize(outline.label, words, width - 22 * unit, TextUtils.TruncateAt.END).toString()
        val wide = words.measureText(text) + 14 * unit
        val tall = words.descent() - words.ascent() + 4 * unit
        val left = max(4 * unit, min(rect.right - 3 * unit - wide, width - 4 * unit - wide))
        val top = (rect.top - 13 * unit).takeIf { it >= 0 } ?: rect.top
        box.set(left, top, left + wide, top + tall)
        mark.style = Paint.Style.FILL
        canvas.drawRoundRect(box, 5 * unit, 5 * unit, mark)
        canvas.drawText(text, left + 7 * unit, top + 2 * unit - words.ascent(), words)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) return NativeDevtools.picking()

        if (event.actionMasked == MotionEvent.ACTION_UP) {
            pick(event.x, event.y)
            performClick()
        }

        return true
    }

    override fun performClick(): Boolean = super.performClick()

    /**
     * Picks the node under ([x], [y]) in this view's pixels: the deepest
     * drawn view there tells the runtime where, and the runtime finds the
     * node, layout-only containers included.
     */
    private fun pick(
        x: Float,
        y: Float,
    ) {
        getLocationInWindow(origin)
        val windowX = origin[0] + x
        val windowY = origin[1] + y

        var view = deepest(parent as? ViewGroup ?: return, windowX, windowY)

        while (view != null && view !== parent) {
            val id = node(view)

            if (id != null) {
                content(view).getLocationInWindow(location)
                val scale = density()
                NativeDevtools.pick(id, (windowX - location[0]) / scale, (windowY - location[1]) / scale)
                refresh()

                return
            }

            view = view.parent as? View
        }
    }

    /** The deepest visible view under a point in window pixels, drawn last first, skipping this overlay. */
    private fun deepest(
        group: ViewGroup,
        x: Float,
        y: Float,
    ): View? {
        for (index in group.childCount - 1 downTo 0) {
            val child = group.getChildAt(index)

            if (child === this || child.visibility != VISIBLE) continue
            child.getLocationInWindow(location)

            if (x < location[0] || y < location[1] || x >= location[0] + child.width || y >= location[1] + child.height) continue

            return (child as? ViewGroup)?.let { deepest(it, x, y) } ?: child
        }

        return null
    }

    /** The view a drawn widget lays its children out in: a scroll view's content. */
    private fun content(view: View): View = (view as? ScrollView)?.getChildAt(0) ?: view

    private companion object {
        const val INTERVAL_MS = 100L
        const val STROKE = 0xFFE500FF.toInt()
        const val FILL = 0x22E500FF
        const val FILL_ALPHA = 0x14
    }
}

/** A checkbox that can be half ticked, for which Android has no picture: a line in its empty box. */
internal class NativeCheckBox(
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

/** A finite slider range mapped to Android's integer track without truncating its values. */
internal class NativeSlider(
    context: Context,
) : SeekBar(context) {
    var minimum = 0.0
    var maximum = 1.0
    var step: Double? = null

    init {
        max = 10000
    }

    fun proposedValue(progress: Int): Double {
        val value = minimum + progress.toDouble() / max * (maximum - minimum)

        val increment = step ?: return value.coerceIn(minimum, maximum)
        val last = floor((maximum - minimum) / increment + 1e-10)
        val index = floor((value - minimum) / increment + 0.5).coerceIn(0.0, last)

        return (minimum + index * increment).coerceIn(minimum, maximum)
    }

    /** How far one key press or one TalkBack swipe goes: Android's twentieth, or a whole step when that is more. */
    fun increment(): Int = maxOf(max / 20, step?.let { (it / (maximum - minimum) * max).roundToInt() } ?: 0)

    /** Android moves by a twentieth, which rounds back to where it was when a step is longer. */
    override fun performAccessibilityAction(
        action: Int,
        arguments: Bundle?,
    ): Boolean {
        val target =
            when (action) {
                AccessibilityNodeInfo.ACTION_SCROLL_FORWARD -> progress + increment()
                AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD -> progress - increment()
                else -> return super.performAccessibilityAction(action, arguments)
            }
        val progress = Bundle()
        progress.putFloat(AccessibilityNodeInfo.ACTION_ARGUMENT_PROGRESS_VALUE, target.coerceIn(0, max).toFloat())

        return super.performAccessibilityAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SET_PROGRESS.id, progress)
    }

    companion object {
        /** A value as a person would write it: 40 rather than 40.0. */
        fun words(value: Double): String =
            java.math
                .BigDecimal(value)
                .setScale(4, java.math.RoundingMode.HALF_UP)
                .stripTrailingZeros()
                .toPlainString()
    }
}

/** Clear focus without letting Android immediately give it back to the first editor. */
internal fun dismissEditor(
    root: ViewGroup,
    editor: EditText,
) {
    root.isFocusableInTouchMode = true
    root.requestFocus()
    editor.clearFocus()
    hideKeyboard(editor)
}

private fun hideKeyboard(editor: EditText) {
    (editor.context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager)
        .hideSoftInputFromWindow(editor.windowToken, 0)
}

/** Observe the down event; let its original target still receive the entire gesture. */
internal fun dismissEditorOutside(
    root: ViewGroup,
    event: MotionEvent,
) {
    if (event.actionMasked != MotionEvent.ACTION_DOWN) return
    val editor = root.findFocus() as? EditText ?: return
    val bounds = Rect()
    // Putting the keyboard away moves a review's panel, which would take its button from under the finger.
    val panel = generateSequence(editor.parent) { it.parent }.firstOrNull { it is NativeDevtoolsPanel } as? View

    if (!(panel ?: editor).getGlobalVisibleRect(bounds) || !bounds.contains(event.rawX.toInt(), event.rawY.toInt())) {
        dismissEditor(root, editor)
    }
}

/**
 * Runs widgets' `transform` and `animation` props on Android's animators, so
 * the guest describes a motion once and the platform plays it.
 *
 * The renderer [touch]es each widget a batch creates, updates, or lays out,
 * before applying its props, then [commit]s the batch: a widget whose
 * transition covers a changed value moves to it from where it is on screen,
 * a new widget enters, and keyframes restart when they change.
 */
internal class NativeMotion(
    private val density: () -> Float,
) {
    private val states = mutableMapOf<Long, State>()
    private val touched = LinkedHashMap<Long, View>()
    private val created = HashSet<Long>()

    /** Views drawn on after their removal while they exit, with their parents. */
    private val exits = mutableMapOf<View, Exit>()

    private class State(
        var props: WidgetProps,
    ) {
        /** The opacity and transform last applied, which a transition compares against. */
        var own: MotionVisual? = null
        var transition: Runner? = null
        var keyframes: MotionKeyframes? = null
        var keyframesAnimator: TimeAnimator? = null

        /** The background color before this batch, for color transitions. */
        var colorBefore: Int? = null
        var layout: ValueAnimator? = null
        var layoutTarget: Rect? = null
        var listening = false

        /** The properties running keyframes move, which transitions leave to them. */
        val keyframesMask
            get() = keyframes?.takeIf { keyframesAnimator?.isStarted == true }?.let { mask(it) } ?: 0
    }

    private class Exit(
        val parent: ViewGroup,
        val animator: Animator,
    )

    /** One run of a curve, moving the properties in [mask] from [from] to [to]. */
    private class Runner(
        val state: State,
        val view: View,
        val from: Look,
        val to: Look,
        var mask: Int,
        val colors: Pair<Int, Int>?,
        val curve: MotionCurve,
        delayMs: Float,
        done: () -> Unit = {},
    ) {
        val animator: ValueAnimator =
            ValueAnimator.ofFloat(0f, 1f).apply {
                duration = curve.durationMs.toLong()
                startDelay = delayMs.toLong()
                interpolator = curveInterpolator(curve)
                addUpdateListener { step(progress(it)) }
                addListener(
                    object : AnimatorListenerAdapter() {
                        override fun onAnimationEnd(animation: Animator) = done()
                    },
                )
            }

        fun step(t: Float) {
            from.lerp(to, t).applyTo(view, mask and state.keyframesMask.inv())

            if (colors != null) {
                (view.background as? GradientDrawable)?.setColor(blend(colors.first, colors.second, t.coerceIn(0f, 1f)))
            }
        }
    }

    /** A widget's opacity and transform in pixels, as the view's own properties hold them. */
    private data class Look(
        val alpha: Float,
        val translationX: Float,
        val translationY: Float,
        val scaleX: Float,
        val scaleY: Float,
        val rotation: Float,
    ) {
        fun lerp(
            to: Look,
            t: Float,
        ) = Look(
            mix(alpha, to.alpha, t).coerceIn(0f, 1f),
            mix(translationX, to.translationX, t),
            mix(translationY, to.translationY, t),
            mix(scaleX, to.scaleX, t),
            mix(scaleY, to.scaleY, t),
            mix(rotation, to.rotation, t),
        )

        fun applyTo(
            view: View,
            mask: Int,
        ) {
            if (mask and ALPHA != 0) view.alpha = alpha

            if (mask and parts(MotionTransform.TRANSLATE) != 0) {
                view.translationX = translationX
                view.translationY = translationY
            }

            if (mask and parts(MotionTransform.SCALE) != 0) {
                view.scaleX = scaleX
                view.scaleY = scaleY
            }

            if (mask and parts(MotionTransform.ROTATE) != 0) view.rotation = rotation
        }

        companion object {
            fun of(view: View) = Look(view.alpha, view.translationX, view.translationY, view.scaleX, view.scaleY, view.rotation)
        }
    }

    /** Notes a widget the batch changes, before its new [props] apply; null props for a layout change. */
    fun touch(
        id: Long,
        view: View,
        props: WidgetProps?,
        isNew: Boolean = false,
    ) {
        val state = states[id]

        if (state == null) {
            if (props == null || (props.transform == null && props.animation == null)) return
            states[id] = State(props)
        } else if (props != null) {
            state.props = props
        }

        val current = states.getValue(id)

        if (isNew) created.add(id)

        if (!touched.containsKey(id)) current.colorBefore = (view.background as? GradientDrawable)?.color?.defaultColor
        touched[id] = view
    }

    /** Applies the batch's motion, once every frame and prop in it is set. */
    fun commit() {
        for ((id, view) in touched) {
            val state = states[id] ?: continue
            update(id, view, state, id in created)
        }

        touched.clear()
        created.clear()
    }

    /** Whether OS-level animation reduction disables motion. */
    private fun reducedMotion(): Boolean = android.os.Build.VERSION.SDK_INT >= 26 && !ValueAnimator.areAnimatorsEnabled()

    private fun update(
        id: Long,
        view: View,
        state: State,
        isNew: Boolean,
    ) {
        val props = state.props
        val animation = props.animation
        val own = MotionVisual((props.opacity ?: 1.0).toFloat(), props.transform)
        val (width, height) = size(view)
        val target = look(own, width, height)
        val previous = state.own
        state.own = own

        if (props.transform == null && animation == null) {
            stop(id, view)
            states.remove(id)
            target.applyTo(view, ALL)

            return
        }

        if (reducedMotion()) {
            state.transition?.animator?.cancel()
            state.keyframesAnimator?.cancel()
            state.keyframesAnimator = null
            state.keyframes = null
            target.applyTo(view, ALL)
            return
        }

        if (animation?.layout != null && !state.listening) {
            state.listening = true
            view.addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
                relayout(id, view, Rect(oldLeft, oldTop, oldRight, oldBottom), Rect(left, top, right, bottom))
            }
        }

        val entering = animation?.entering

        if (isNew && entering != null) {
            state.transition?.animator?.cancel()
            val from = look(entering.visual.over(own), width, height)
            from.applyTo(view, ALL)
            state.transition =
                Runner(state, view, from, target, ALL, null, entering.curve, entering.delayMs).also { it.animator.start() }
        } else {
            transition(state, view, previous, own, target, animation?.transition)
        }

        keyframes(state, view, animation?.keyframes)
    }

    private fun transition(
        state: State,
        view: View,
        previous: MotionVisual?,
        own: MotionVisual,
        target: Look,
        transition: MotionTransition?,
    ) {
        val covers = transition?.properties ?: 0
        var changed = 0

        if (previous != null && previous.opacity != own.opacity) changed = changed or ALPHA

        if (previous != null && previous.transform != own.transform) changed = changed or TRANSFORM
        val animate =
            changed and
                (
                    (if (covers and MotionTransition.OPACITY != 0) ALPHA else 0) or
                        (if (covers and MotionTransition.TRANSFORM != 0) TRANSFORM else 0)
                )
        val colorAfter = (view.background as? GradientDrawable)?.color?.defaultColor
        val colorBefore = state.colorBefore ?: Color.TRANSPARENT
        val colors =

            if (covers and MotionTransition.COLORS != 0 && colorAfter != null && colorBefore != colorAfter) {
                colorBefore to colorAfter
            } else {
                null
            }

        val running = state.transition?.takeIf { it.animator.isStarted }
        val keep = running?.mask?.and(changed.inv()) ?: 0
        val free = ALL and state.keyframesMask.inv()

        if (transition == null || (animate == 0 && colors == null)) {
            // Values that changed without a transition jump; a running
            // transition keeps moving the rest, toward their new targets.
            target.applyTo(view, free and keep.inv())

            if (running == null) return
            running.mask = keep

            if (keep != 0 && running.to != target) {
                restart(state, view, target, keep, null, running.curve, 0f)
            } else if (keep == 0) {
                running.animator.cancel()
            }

            return
        }

        val mask = animate or keep
        target.applyTo(view, free and mask.inv())
        restart(state, view, target, mask, colors, transition.curve, transition.delayMs)
    }

    private fun restart(
        state: State,
        view: View,
        target: Look,
        mask: Int,
        colors: Pair<Int, Int>?,
        curve: MotionCurve,
        delayMs: Float,
    ) {
        state.transition?.animator?.cancel()
        state.transition = Runner(state, view, Look.of(view), target, mask, colors, curve, delayMs).also { it.animator.start() }
    }

    private fun keyframes(
        state: State,
        view: View,
        keyframes: MotionKeyframes?,
    ) {
        if (keyframes == state.keyframes) return
        state.keyframesAnimator?.cancel()
        state.keyframesAnimator = null
        state.keyframes = keyframes

        if (keyframes == null) {
            state.own?.let { look(it, size(view)).applyTo(view, ALL) }

            return
        }

        val mask = mask(keyframes)
        state.keyframesAnimator =
            TimeAnimator().apply {
                setTimeListener { animator, total, _ ->
                    val own = state.own ?: MotionVisual()
                    val sample = keyframes.sample(total.toFloat(), own)

                    if (sample == null) {
                        look(own, size(view)).applyTo(view, mask)
                        animator.end()
                    } else {
                        look(sample, size(view)).applyTo(view, mask)
                    }
                }
                start()
            }
    }

    /** Moves [view] from its [old] frame to its [new] one, when its layout animates. */
    private fun relayout(
        id: Long,
        view: View,
        old: Rect,
        new: Rect,
    ) {
        val state = states[id] ?: return
        val curve = state.props.animation?.layout

        // A layout pass that put the view at its target mid-move leaves the move running.
        if (curve == null || old.isEmpty || old == new || (state.layout?.isRunning == true && state.layoutTarget == new)) return
        val running = state.layout

        running?.cancel()
        state.layoutTarget = Rect(new)
        val from = Rect(old)
        state.layout =
            ValueAnimator.ofFloat(0f, 1f).apply {
                duration = curve.durationMs.toLong()
                interpolator = curveInterpolator(curve)
                addUpdateListener {
                    val t = progress(it)
                    view.left = mix(from.left.toFloat(), new.left.toFloat(), t).toInt()
                    view.top = mix(from.top.toFloat(), new.top.toFloat(), t).toInt()
                    view.right = mix(from.right.toFloat(), new.right.toFloat(), t).toInt()
                    view.bottom = mix(from.bottom.toFloat(), new.bottom.toFloat(), t).toInt()
                }
                start()
            }
        view.left = from.left
        view.top = from.top
        view.right = from.right

        view.bottom = from.bottom
    }

    /**
     * Starts [view]'s exit when its props have one: it leaves [parent]'s children,
     * so indices stay right, but [parent] draws it until the exit ends.
     */
    fun exit(
        id: Long,
        view: View,
        parent: ViewGroup,
    ): Boolean {
        if (reducedMotion()) return false
        val state = states[id] ?: return false
        val exiting = state.props.animation?.exiting ?: return false
        val own = state.own ?: return false
        val (width, height) = size(view)
        state.transition?.animator?.cancel()
        parent.startViewTransition(view)
        parent.removeView(view)
        state.keyframesAnimator?.cancel()
        state.keyframes = null
        val runner =
            Runner(state, view, Look.of(view), look(exiting.visual.over(own), width, height), ALL, null, exiting.curve, exiting.delayMs) {
                if (exits[view]?.parent === parent) finishExit(view)
            }
        exits[view] = Exit(parent, runner.animator)
        runner.animator.start()

        return true
    }

    /** Whether [view] is exiting or inside a view that is. */
    fun exiting(view: View): Boolean {
        if (exits.isEmpty()) return false
        var current: View? = view

        while (current != null) {
            if (current in exits) return true
            current = current.parent as? View
        }

        return false
    }

    /** Stops [view]'s exit and puts it back as it was, when it is inserted again. */
    fun cancelExit(view: View) {
        val exit = exits.remove(view) ?: return
        exit.animator.removeAllListeners()
        exit.animator.cancel()
        exit.parent.endViewTransition(view)

        val id = view.tag as? Long ?: return
        val state = states[id] ?: return
        state.own?.let { look(it, size(view)).applyTo(view, ALL) }
        keyframes(state, view, state.props.animation?.keyframes)
    }

    /** Ends the exits drawn inside [parent], before it is reused. */
    fun finishExits(parent: View) {
        exits.entries
            .filter { it.value.parent === parent }
            .map { it.key }
            .forEach(::finishExit)
    }

    private fun finishExit(view: View) {
        val exit = exits.remove(view) ?: return
        exit.animator.removeAllListeners()
        exit.animator.cancel()
        exit.parent.endViewTransition(view)
    }

    /** Stops [id]'s motion and resets its view, when it is deleted. */
    fun forget(
        id: Long,
        view: View,
    ) {
        if (view !in exits) stop(id, view)
        states.remove(id)
        touched.remove(id)
    }

    private fun stop(
        id: Long,
        view: View,
    ) {
        val state = states[id] ?: return
        state.transition?.animator?.cancel()
        state.keyframesAnimator?.cancel()
        state.layout?.cancel()
        state.transition = null
        state.keyframesAnimator = null
        state.keyframes = null
        state.layout = null

        view.translationX = 0f
        view.translationY = 0f
        view.scaleX = 1f
        view.scaleY = 1f
        view.rotation = 0f
    }

    fun clear() {
        exits.keys.toList().forEach(::finishExit)

        for (state in states.values) {
            state.transition?.animator?.cancel()
            state.keyframesAnimator?.cancel()
            state.layout?.cancel()
        }

        states.clear()
        touched.clear()
        created.clear()
    }

    /** The view's size in pixels: its laid-out frame, or the one the renderer just assigned. */
    private fun size(view: View): Pair<Float, Float> {
        val params = view.layoutParams

        return if (params != null && params.width >= 0 && params.height >= 0) {
            params.width.toFloat() to params.height.toFloat()
        } else {
            view.width.toFloat() to view.height.toFloat()
        }
    }

    private fun look(
        visual: MotionVisual,
        size: Pair<Float, Float>,
    ) = look(visual, size.first, size.second)

    private fun look(
        visual: MotionVisual,
        width: Float,
        height: Float,
    ): Look {
        val transform = visual.transform ?: MotionTransform.IDENTITY
        val density = density()

        return Look(
            visual.opacity ?: 1f,
            transform.translateX.resolve(width, density),
            transform.translateY.resolve(height, density),
            transform.scaleX,
            transform.scaleY,
            transform.rotate,
        )
    }

    private companion object {
        const val ALPHA = 1

        /** The transform parts, shifted past [ALPHA]. */
        const val TRANSFORM = (MotionTransform.TRANSLATE or MotionTransform.SCALE or MotionTransform.ROTATE) shl 1
        const val ALL = ALPHA or TRANSFORM

        /** Transform [parts] as mask bits beside [ALPHA]. */
        fun parts(parts: Int) = parts shl 1

        fun mask(keyframes: MotionKeyframes) = (if (keyframes.animatesOpacity) ALPHA else 0) or parts(keyframes.animatedParts)

        /** The animator's eased progress, exactly one at its end: a spring's curve stops a hair short. */
        fun progress(animator: ValueAnimator) = if (animator.animatedFraction >= 1f) 1f else animator.animatedValue as Float

        fun curveInterpolator(curve: MotionCurve): TimeInterpolator =
            when (curve) {
                is MotionCurve.Timing -> {
                    val easing = curve.easing
                    if (easing ==
                        MotionEasing.LINEAR
                    ) {
                        LinearInterpolator()
                    } else {
                        PathInterpolator(easing.x1, easing.y1, easing.x2, easing.y2)
                    }
                }

                is MotionCurve.Spring -> {
                    TimeInterpolator { curve.progress(it) }
                }
            }

        fun blend(
            from: Int,
            to: Int,
            t: Float,
        ): Int =
            Color.argb(
                mix(Color.alpha(from).toFloat(), Color.alpha(to).toFloat(), t).toInt(),
                mix(Color.red(from).toFloat(), Color.red(to).toFloat(), t).toInt(),
                mix(Color.green(from).toFloat(), Color.green(to).toFloat(), t).toInt(),
                mix(Color.blue(from).toFloat(), Color.blue(to).toFloat(), t).toInt(),
            )
    }
}
