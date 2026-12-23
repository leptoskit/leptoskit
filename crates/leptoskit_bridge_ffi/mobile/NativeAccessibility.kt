package dev.leptoskit.mobile

import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.EditText
import android.widget.ScrollView
import java.util.WeakHashMap

/**
 * Tells TalkBack the roles, states and live regions an app declares with ARIA.
 *
 * Android's own controls describe themselves, and a view the app says nothing
 * about keeps Android's description, so only a view with ARIA properties
 * carries a delegate.
 */
internal class NativeAccessibility {
    private val delegates = WeakHashMap<View, AriaDelegate>()

    fun apply(
        widget: View,
        props: WidgetProps,
    ) {
        val aria = props.aria

        if (aria == null) {
            // A reused view, or one whose app took its ARIA properties back.
            if (delegates.isNotEmpty() && delegates.remove(widget) != null) {
                describe(widget, WidgetAria(), null)
                widget.accessibilityDelegate = null
            }

            return
        }
        val known = delegates[widget]

        if (known?.aria == aria && known.label == props.accessibilityLabel) return
        describe(widget, aria, props.accessibilityLabel)

        if (known == null) {
            val delegate = AriaDelegate(aria, props.accessibilityLabel)
            delegates[widget] = delegate
            widget.accessibilityDelegate = delegate
        } else {
            val changed = known.aria != aria
            known.aria = aria
            known.label = props.accessibilityLabel

            if (changed) announceState(widget)
        }
    }

    /** The properties Android keeps on the view, rather than asking the delegate for them. */
    private fun describe(
        widget: View,
        aria: WidgetAria,
        label: String?,
    ) {
        widget.importantForAccessibility =
            when (aria.hidden) {
                true -> View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
                false -> View.IMPORTANT_FOR_ACCESSIBILITY_YES
                null -> View.IMPORTANT_FOR_ACCESSIBILITY_AUTO
            }
        widget.accessibilityLiveRegion =
            when (aria.live) {
                "polite" -> View.ACCESSIBILITY_LIVE_REGION_POLITE
                "assertive" -> View.ACCESSIBILITY_LIVE_REGION_ASSERTIVE
                else -> View.ACCESSIBILITY_LIVE_REGION_NONE
            }

        if (Build.VERSION.SDK_INT >= 28) {
            // TalkBack reads a pane's title when it appears, as it does an activity's.
            widget.accessibilityPaneTitle = label.takeIf { aria.role in PANES }
            // One stop, named by its label, instead of a stop for each part.
            widget.isScreenReaderFocusable = label != null && aria.role in READ_AS_ONE
        }
    }

    /** TalkBack repeats the state of the view it is on when that state changes. */
    private fun announceState(widget: View) {
        val manager = widget.context.getSystemService(AccessibilityManager::class.java)

        if (manager?.isEnabled != true) return
        @Suppress("DEPRECATION")
        val event = AccessibilityEvent.obtain(AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED)
        event.contentChangeTypes =
            if (Build.VERSION.SDK_INT >= 30) {
                AccessibilityEvent.CONTENT_CHANGE_TYPE_STATE_DESCRIPTION
            } else {
                AccessibilityEvent.CONTENT_CHANGE_TYPE_UNDEFINED
            }
        widget.sendAccessibilityEventUnchecked(event)
    }

    private inner class AriaDelegate(
        var aria: WidgetAria,
        var label: String?,
    ) : View.AccessibilityDelegate() {
        override fun onInitializeAccessibilityNodeInfo(
            host: View,
            info: AccessibilityNodeInfo,
        ) {
            super.onInitializeAccessibilityNodeInfo(host, info)
            role(info)
            states(host, info)
            hints(host, info)

            if (aria.role in TABLES || aria.role in CELLS) grid(host, info) else collection(host, info)
        }

        private fun role(info: AccessibilityNodeInfo) {
            val role = aria.role

            if (role == "heading" && Build.VERSION.SDK_INT >= 28) info.isHeading = true
            // A toggle button is on or off, where a button is only pressed.
            val name = if (aria.pressed != null) "ToggleButton" else CLASSES[role]

            if (name != null) info.className = "android.widget.$name"
        }

        private fun states(
            host: View,
            info: AccessibilityNodeInfo,
        ) {
            val current = aria.current != null && aria.current != "false"

            if (aria.selected != null || current) info.isSelected = aria.selected == true || current
            // A switch is always on or off, and off until the app says otherwise.
            // Android's own switch has already said which.
            val checked = aria.checked ?: aria.pressed ?: "false".takeIf { aria.role == "switch" && !info.isCheckable }

            if (checked != null) {
                info.isCheckable = true
                info.isChecked = checked == "true"

                if (checked == "mixed") info.since36("setChecked", Int::class.java, CHECKED_PARTIAL)
            }
            aria.expanded?.let { expanded ->
                // TalkBack tells the state from what is left to do: it calls a view that can be expanded
                // collapsed.
                info.addAction(
                    if (expanded) {
                        AccessibilityNodeInfo.AccessibilityAction.ACTION_COLLAPSE
                    } else {
                        AccessibilityNodeInfo.AccessibilityAction.ACTION_EXPAND
                    },
                )
                info.since36("setExpandedState", Int::class.java, if (expanded) EXPANDED_FULL else EXPANDED_COLLAPSED)
            }

            if (aria.invalid != null && aria.invalid != "false") info.isContentInvalid = true

            if (aria.required == true) info.since36("setFieldRequired", Boolean::class.java, true)

            if (aria.readOnly == true && host is EditText) info.isEditable = false
        }

        private fun hints(
            host: View,
            info: AccessibilityNodeInfo,
        ) {
            aria.valueText?.let { if (Build.VERSION.SDK_INT >= 30) info.stateDescription = it }
            aria.roleDescription?.let { info.extras.putCharSequence(ROLE_DESCRIPTION, it) }
            // A field's hint is its placeholder, so a description goes beside it.
            aria.description?.let { if (Build.VERSION.SDK_INT >= 28) info.tooltipText = it else info.hintText = it }
        }

        /** Says how many items a list has, and which of them this is. */
        private fun collection(
            host: View,
            info: AccessibilityNodeInfo,
        ) {
            if (aria.role in COLLECTIONS && host is ViewGroup) {
                val across = aria.role == "tablist"
                val count = itemCount(host)
                @Suppress("DEPRECATION")
                info.collectionInfo =
                    AccessibilityNodeInfo.CollectionInfo.obtain(
                        if (across) 1 else count,
                        if (across) count else 1,
                        false,
                    )
            }
            val items = host.parent as? ViewGroup
            val list = delegates[items] ?: (items?.parent as? ScrollView)?.let(delegates::get)
            val listed = list?.aria?.role in COLLECTIONS

            if (aria.posInSet == null && !listed) return
            val index = aria.posInSet?.minus(1) ?: items?.indexOfChild(host) ?: return
            val across = list?.aria?.role == "tablist"
            @Suppress("DEPRECATION")
            info.collectionItemInfo =
                AccessibilityNodeInfo.CollectionItemInfo.obtain(
                    if (across) 0 else index,
                    1,
                    if (across) index else 0,
                    1,
                    false,
                    info.isSelected,
                )
        }

        /** Says how many rows and columns a table has, and which of them a cell is in. */
        private fun grid(
            host: View,
            info: AccessibilityNodeInfo,
        ) {
            if (aria.role in TABLES) {
                val rows = inside(host) { it.role == "row" }
                @Suppress("DEPRECATION")
                info.collectionInfo =
                    AccessibilityNodeInfo.CollectionInfo.obtain(
                        aria.rowCount?.takeIf { it > 0 } ?: rows.size,
                        aria.columnCount?.takeIf { it > 0 } ?: rows.maxOfOrNull { cells(it).size } ?: 0,
                        false,
                    )

                return
            }
            val row = around(host) { it.role == "row" } ?: return
            val table = around(row) { it.role in TABLES } ?: return
            val rowIndex = delegates[row]?.aria?.rowIndex ?: (inside(table) { it.role == "row" }.indexOf(row) + 1)
            val columnIndex = aria.columnIndex ?: (cells(row).indexOf(host) + 1)
            @Suppress("DEPRECATION")
            info.collectionItemInfo =
                AccessibilityNodeInfo.CollectionItemInfo.obtain(
                    rowIndex - 1,
                    1,
                    columnIndex - 1,
                    1,
                    aria.role in HEADERS,
                    info.isSelected,
                )
        }

        private fun cells(row: View) = inside(row) { it.role in CELLS }

        /** The views inside [view] that are [wanted], without those inside one of them, in order. */
        private fun inside(
            view: View,
            wanted: (WidgetAria) -> Boolean,
        ): List<View> {
            val group = view as? ViewGroup ?: return emptyList()

            return (0 until group.childCount).map(group::getChildAt).flatMap { child ->
                if (delegates[child]?.aria?.let(wanted) == true) listOf(child) else inside(child, wanted)
            }
        }

        /** The nearest view around [view] that is [wanted]. */
        private fun around(
            view: View,
            wanted: (WidgetAria) -> Boolean,
        ): View? =
            generateSequence(view.parent as? View) { it.parent as? View }
                .firstOrNull { delegates[it]?.aria?.let(wanted) == true }

        /** The items on screen, or how many there are in all when an item says so. */
        private fun itemCount(list: ViewGroup): Int {
            val items = if (list is ScrollView) list.getChildAt(0) as? ViewGroup ?: return 0 else list

            return (0 until items.childCount)
                .mapNotNull { delegates[items.getChildAt(it)]?.aria?.setSize }
                .plus(items.childCount)
                .max()
        }

        override fun performAccessibilityAction(
            host: View,
            action: Int,
            args: Bundle?,
        ): Boolean {
            // Opening and closing is what pressing the control does.
            if (aria.expanded != null &&
                (action == AccessibilityNodeInfo.ACTION_EXPAND || action == AccessibilityNodeInfo.ACTION_COLLAPSE)
            ) {
                return host.isEnabled && host.performClick()
            }

            return super.performAccessibilityAction(host, action, args)
        }
    }

    /** Calls a setter Android 16 added, by name: an app may still compile against an older platform. */
    private fun AccessibilityNodeInfo.since36(
        setter: String,
        type: Class<*>,
        value: Any,
    ) {
        if (Build.VERSION.SDK_INT < 36) return
        AccessibilityNodeInfo::class.java.getMethod(setter, type).invoke(this, value)
    }

    private companion object {
        /** `AccessibilityNodeInfoCompat` stores the role's name here for every version of TalkBack. */
        const val ROLE_DESCRIPTION = "AccessibilityNodeInfo.roleDescription"

        // `AccessibilityNodeInfo.CHECKED_STATE_PARTIAL`, `EXPANDED_STATE_COLLAPSED` and `EXPANDED_STATE_FULL`.
        const val CHECKED_PARTIAL = 2
        const val EXPANDED_COLLAPSED = 1
        const val EXPANDED_FULL = 3

        val PANES = setOf("dialog", "alertdialog")

        /** Roles whose items TalkBack counts. */
        val COLLECTIONS = setOf("list", "listbox", "menu", "menubar", "radiogroup", "tablist", "tree", "feed")

        val TABLES = setOf("table", "grid", "treegrid")
        val HEADERS = setOf("columnheader", "rowheader")
        val CELLS = HEADERS + setOf("cell", "gridcell")

        /** Roles read as one thing. The same list as `Role::reads_as_one` in `leptoskit_native`. */
        val READ_AS_ONE =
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

        /** TalkBack names a control by the widget class it says it is. */
        val CLASSES =
            mapOf(
                "button" to "Button",
                "checkbox" to "CheckBox",
                "combobox" to "Spinner",
                "feed" to "ListView",
                "grid" to "GridView",
                "img" to "ImageView",
                "list" to "ListView",
                "listbox" to "ListView",
                "menu" to "ListView",
                "menuitem" to "Button",
                "menuitemcheckbox" to "CheckBox",
                "menuitemradio" to "RadioButton",
                "meter" to "ProgressBar",
                "option" to "Button",
                "progressbar" to "ProgressBar",
                "radio" to "RadioButton",
                "searchbox" to "EditText",
                "slider" to "SeekBar",
                "spinbutton" to "SeekBar",
                "switch" to "Switch",
                "tab" to "Button",
                "table" to "GridView",
                "tablist" to "TabWidget",
                "textbox" to "EditText",
                "tree" to "ListView",
                "treegrid" to "GridView",
                "treeitem" to "Button",
            )
    }
}
