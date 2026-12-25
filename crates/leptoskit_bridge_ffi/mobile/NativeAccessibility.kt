package dev.leptoskit.mobile

import android.graphics.Rect
import android.os.Build
import android.os.Bundle
import android.text.SpannableString
import android.text.Spanned
import android.text.style.LocaleSpan
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.AdapterView
import android.widget.EditText
import android.widget.ImageView
import android.widget.RadioButton
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.TextView
import android.widget.ToggleButton
import java.time.Duration
import java.util.Collections
import java.util.Locale
import java.util.WeakHashMap

/**
 * Tells TalkBack the roles, states and live regions an app declares with ARIA.
 *
 * Android's own controls describe themselves, and a view the app says nothing
 * about keeps Android's description, so only a view with ARIA properties
 * carries an [AriaDelegate], and one whose name TalkBack would not read as it
 * is: a text field's, or that of a group with something inside.
 */
internal class NativeAccessibility {
    private val delegates = WeakHashMap<View, AriaDelegate>()

    /** The languages the app names, by the view that holds what is in them. */
    private val languages = WeakHashMap<View, Locale>()

    /** What a view without ARIA has: a view around it may name the language its words are in. */
    private val plain = LanguageDelegate()

    fun apply(
        widget: View,
        props: WidgetProps,
    ) {
        val language = props.language

        if (language != null) {
            languages[widget] = Locale.forLanguageTag(language)
        } else if (languages.isNotEmpty()) {
            languages.remove(widget)
        }
        val named = props.accessibilityLabel != null && (widget is EditText || (widget is ViewGroup && !widget.isClickable))
        val mixed = widget is NativeCheckBox && widget.mixed
        val described = props.aria ?: WidgetAria().takeIf { mixed || (named && widget !is AdapterView<*>) }
        val aria = if (mixed) described?.copy(checked = "mixed") else described

        if (aria == null) {
            // A reused view, or one whose app took its ARIA properties back.
            val before = (if (delegates.isEmpty()) null else delegates.remove(widget)) ?: return
            describe(widget, WidgetAria(), null)
            widget.importantForAccessibility = natural(widget)
            widget.accessibilityDelegate = if (isLayout(widget)) null else plain
            announceState(widget, before.aria, WidgetAria())

            return
        }
        val known = delegates[widget]
        val before = known?.aria ?: WidgetAria()

        known?.mixedLabel = props.mixedLabel
        known?.roleLabel = props.roleLabel

        if (known?.aria == aria && known.label == props.accessibilityLabel) return
        describe(widget, aria, props.accessibilityLabel)

        if (known == null) {
            val delegate = AriaDelegate(aria, props.accessibilityLabel, props.mixedLabel, props.roleLabel)
            delegates[widget] = delegate
            widget.accessibilityDelegate = delegate
        } else {
            known.aria = aria
            known.label = props.accessibilityLabel
        }
        announceState(widget, before, aria)
    }

    /** Prepares a view the renderer has just made, or takes up again: that one keeps its delegate for [apply]. */
    fun adopt(widget: View) {
        if (!isLayout(widget) && widget !in delegates) widget.accessibilityDelegate = plain

        if (widget in said) said[widget] = null

        when (widget) {
            is NativeSelectSpinner -> widget.spoken = { spoken(widget, it) }
            is NativeColorButton -> widget.spoken = { spoken(widget, it) }
        }
    }

    /** The language [view] is in, if the app has said. An overlay is in the language of its place in the tree. */
    private fun language(view: View): Locale? {
        if (languages.isEmpty()) return null

        return generateSequence(view) { (it as? NativeOverlayContent)?.owner ?: it.parent as? View }
            .firstNotNullOfOrNull(languages::get)
    }

    /** The app's [words], marked with the language [view] is in, which is how TalkBack chooses a voice. */
    fun spoken(
        view: View,
        words: CharSequence?,
    ): CharSequence? {
        if (words.isNullOrEmpty()) return words
        val language = language(view) ?: return words

        return SpannableString(words).apply {
            if (getSpans(0, length, LocaleSpan::class.java).isEmpty()) {
                setSpan(LocaleSpan(language), 0, length, Spanned.SPAN_INCLUSIVE_INCLUSIVE)
            }
        }
    }

    /** Has TalkBack say what a hint shows, in a window it does not go into, through the window of [below]. */
    fun announceHint(
        hint: NativeOverlayContent,
        below: View,
    ) = announce(below, spoken(hint, words(hint)))

    /** The properties Android keeps on the view, rather than asking the delegate for them. */
    private fun describe(
        widget: View,
        aria: WidgetAria,
        label: String?,
    ) {
        // Left to choose, Android drops a view that only the app calls a heading or a list.
        widget.importantForAccessibility =
            when {
                aria.hidden == true -> View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
                aria.role in IGNORED && widget is ImageView -> View.IMPORTANT_FOR_ACCESSIBILITY_NO
                aria.role in IGNORED && label == null -> natural(widget)
                else -> View.IMPORTANT_FOR_ACCESSIBILITY_YES
            }
        widget.accessibilityLiveRegion =
            when (aria.live) {
                "polite" -> View.ACCESSIBILITY_LIVE_REGION_POLITE
                "assertive" -> View.ACCESSIBILITY_LIVE_REGION_ASSERTIVE
                else -> View.ACCESSIBILITY_LIVE_REGION_NONE
            }

        if (widget.accessibilityLiveRegion == View.ACCESSIBILITY_LIVE_REGION_NONE) {
            said.remove(widget)
        } else if (!said.containsKey(widget)) {
            said[widget] = null
        }

        if (widget.accessibilityLiveRegion != View.ACCESSIBILITY_LIVE_REGION_POLITE) quiet.remove(widget)

        if (Build.VERSION.SDK_INT >= 28) {
            // TalkBack reads a pane's title when it appears, as it does an activity's. Without one it calls
            // a popover "Popup window".
            widget.accessibilityPaneTitle = label.takeIf { aria.role in PANES || widget is NativeOverlayContent }
            // One stop instead of a stop for each part.
            widget.isScreenReaderFocusable = (label != null && aria.role in READ_AS_ONE) || aria.role in ITEMS
        }
    }

    /** Whether a view only holds others. Android looks past it, but no longer once it has a delegate. */
    private fun isLayout(widget: View) = widget is ViewGroup && widget !is AdapterView<*> && !widget.isClickable

    /** What Android's own constructors choose: only a container is looked past until it has something to say. */
    private fun natural(widget: View): Int =
        if (widget is ViewGroup && widget !is AdapterView<*> && widget.contentDescription == null) {
            View.IMPORTANT_FOR_ACCESSIBILITY_AUTO
        } else {
            View.IMPORTANT_FOR_ACCESSIBILITY_YES
        }

    /**
     * TalkBack says the state of the view it is on again when that state changes. A description is no state to
     * it, so the new one goes with the event: it is how a column says that it is sorted. A view that TalkBack is
     * not on yet keeps its description to itself. A form that fails moves focus to the field that is wrong, and
     * TalkBack reads what is wrong with it there.
     */
    private fun announceState(
        widget: View,
        before: WidgetAria,
        aria: WidgetAria,
    ) {
        if (before == aria || !widget.isAttachedToWindow) return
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

        if (widget.isAccessibilityFocused) {
            aria.description?.takeIf { it != before.description }?.let { event.text.add(spoken(widget, it)) }
        }
        widget.sendAccessibilityEventUnchecked(event)
    }

    /** What each live region said last, by its view, or `null` for one that has just come. */
    private val said = WeakHashMap<View, String?>()

    /**
     * The polite regions whose words are still those they came with. That is no news, so TalkBack takes them for
     * plain text, and a screen that opens with a status line doesn't read it out.
     */
    private val quiet = Collections.newSetFromMap(WeakHashMap<View, Boolean>())

    /**
     * Finds out which live regions have news, and says it for those out of sight. TalkBack listens only to what is
     * on the screen, and an alert may be further down the page than the button that caused it.
     *
     * TalkBack breaks off what it says to name a control that gets focus. So [afterFocus], when one just has, the
     * news waits until TalkBack is on that.
     */
    fun announceNews(afterFocus: Boolean = false) {
        for (entry in said) {
            val view = entry.key
            val words = words(view)
            val before = entry.setValue(words)

            if (before == words) continue

            if (before == null && view.accessibilityLiveRegion == View.ACCESSIBILITY_LIVE_REGION_POLITE) {
                quiet += view
                continue
            }
            quiet -= view

            if (words.isEmpty()) continue

            if (afterFocus) {
                quiet += view
                val say =
                    Runnable {
                        // It has changed again since, and TalkBack has said so.
                        if (!quiet.remove(view) || said[view] != words) return@Runnable

                        if (view.isShown) announce(view, spoken(view, words))
                    }
                view.postDelayed(say, FOCUS_PAUSE)
                continue
            }
            // Once Android has made room for the new words: an empty region is nowhere on the screen either.
            view.post { if (view.isShown && !view.getGlobalVisibleRect(Rect())) announce(view, spoken(view, words)) }
        }
    }

    private open inner class LanguageDelegate : View.AccessibilityDelegate() {
        final override fun onInitializeAccessibilityNodeInfo(
            host: View,
            info: AccessibilityNodeInfo,
        ) {
            super.onInitializeAccessibilityNodeInfo(host, info)
            // Android's own words for a state, such as "on", are in the language of the device.
            if (Build.VERSION.SDK_INT >= 30 && (host is NativeSelectSpinner || (host as? NativeCheckBox)?.mixed == true)) {
                info.stateDescription = spoken(host, info.stateDescription)
            }
            describe(host, info)

            if (host.isClickable || host is SeekBar || host.accessibilityLiveRegion != View.ACCESSIBILITY_LIVE_REGION_NONE) {
                sayEveryChange(info)
            }

            if (languages.isEmpty()) return
            info.text = spoken(host, info.text)
            info.contentDescription = spoken(host, info.contentDescription)
            info.hintText = spoken(host, info.hintText)

            if (Build.VERSION.SDK_INT >= 28) {
                info.tooltipText = spoken(host, info.tooltipText)
                info.paneTitle = spoken(host, info.paneTitle)
            }

            if (Build.VERSION.SDK_INT >= 34) info.containerTitle = spoken(host, info.containerTitle)
        }

        /** Adds what the app says of the view to what Android does. */
        protected open fun describe(
            host: View,
            info: AccessibilityNodeInfo,
        ) = Unit

        override fun onPopulateAccessibilityEvent(
            host: View,
            event: AccessibilityEvent,
        ) {
            super.onPopulateAccessibilityEvent(host, event)

            // The title of a dialog that opens.
            if (event.eventType == AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED) event.text.replaceAll { spoken(host, it) }
        }
    }

    private inner class AriaDelegate(
        var aria: WidgetAria,
        var label: String?,
        var mixedLabel: String?,
        var roleLabel: String?,
    ) : LanguageDelegate() {
        override fun describe(
            host: View,
            info: AccessibilityNodeInfo,
        ) {
            role(info)
            name(host, info)
            states(host, info)
            hints(host, info)

            info.liveRegion = if (host in quiet) View.ACCESSIBILITY_LIVE_REGION_NONE else host.accessibilityLiveRegion

            if (aria.role in TABLES || aria.role in CELLS) grid(host, info) else collection(host, info)
        }

        private fun role(info: AccessibilityNodeInfo) {
            val role = aria.role

            if (role == "heading" && Build.VERSION.SDK_INT >= 28) info.isHeading = true
            // A toggle button is on or off, where a button is only pressed.
            val name = if (aria.pressed != null) "ToggleButton" else CLASSES[role]

            if (name != null) info.className = "android.widget.$name"
        }

        /** Puts the app's name for the view where TalkBack reads it. */
        private fun name(
            host: View,
            info: AccessibilityNodeInfo,
        ) {
            val label = label ?: return

            if (host is EditText) {
                // TalkBack reads what a field holds and then its hint, and never its content description.
                info.contentDescription = null
                info.hintText = label

                if (host.text.isEmpty()) {
                    info.text = listOfNotNull(label, host.hint).distinct().joinToString(", ")
                    info.isShowingHintText = true
                    // TalkBack leaves out the hint of an empty text field, and not of a drop-down list.
                    if (aria.role == "combobox") info.hintText = null
                }
            } else if (isGroup(host)) {
                // A view that has a content description is read as that alone, whatever is inside. The name of a
                // live region is its news.
                val holds =
                    host.accessibilityLiveRegion == View.ACCESSIBILITY_LIVE_REGION_NONE && holdsParts(host as ViewGroup)
                info.contentDescription = label.takeUnless { holds }

                // A cell is named by its column already.
                if (Build.VERSION.SDK_INT >= 34) info.containerTitle = label.takeIf { holds && aria.role !in CELLS }
            }
        }

        /** Whether this is a container whose name goes with what is inside it, rather than standing for it. */
        private fun isGroup(host: View): Boolean =
            host is ViewGroup && !host.isClickable && aria.role !in READ_AS_ONE && aria.role !in COLLECTIONS && aria.role !in TABLES

        private fun holdsParts(group: ViewGroup): Boolean =
            (0 until group.childCount).map(group::getChildAt).any { child ->
                child.visibility == View.VISIBLE &&
                    child.importantForAccessibility != View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS &&
                    (child.isImportantForAccessibility || (child is ViewGroup && holdsParts(child)))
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

                if (checked == "mixed") {
                    info.since36("setChecked", Int::class.java, CHECKED_PARTIAL)

                    // TalkBack would call that "not checked", on Android 16 as well, and a switch "off".
                    if (Build.VERSION.SDK_INT >= 30) info.stateDescription = spoken(host, mixedLabel)
                }

                if (Build.VERSION.SDK_INT >= 30 && info.stateDescription == null) {
                    info.stateDescription = stateWord(host, info.className, checked == "true")
                }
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

        /** What Android's own switches, toggle buttons and radio buttons say of their state. */
        private fun stateWord(
            host: View,
            name: CharSequence?,
            on: Boolean,
        ): CharSequence? =
            when (name) {
                in TOGGLES -> ToggleButton(host.context).run { if (on) textOn else textOff }
                RADIO -> RadioButton(host.context).apply { isChecked = on }.stateDescription
                else -> null
            }

        private fun hints(
            host: View,
            info: AccessibilityNodeInfo,
        ) {
            aria.valueText?.let { if (Build.VERSION.SDK_INT >= 30) info.stateDescription = spoken(host, it) }
            (aria.roleDescription ?: roleLabel ?: ROLE_WORDS[aria.role])?.let {
                info.extras.putCharSequence(ROLE_DESCRIPTION, spoken(host, it))
            }
            aria.description?.let {
                when {
                    // How a column is sorted: TalkBack repeats a state that changes.
                    aria.role in HEADERS && Build.VERSION.SDK_INT >= 30 -> info.stateDescription = spoken(host, it)

                    // A field's hint is its name, so a description goes beside it.
                    Build.VERSION.SDK_INT >= 28 -> info.tooltipText = it

                    else -> info.hintText = listOfNotNull(info.hintText, it).joinToString(", ")
                }
            }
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
                .maxOrNull() ?: items.childCount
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

    companion object {
        /**
         * Has TalkBack say each change of a view: the news in it, or what a press on it did. TalkBack may leave
         * out what the same view has to say for half a minute, as it would for a clock.
         */
        private fun sayEveryChange(info: AccessibilityNodeInfo) {
            if (Build.VERSION.SDK_INT >= 34) {
                info.minDurationBetweenContentChanges = Duration.ofMillis(CHANGE_PAUSE)
            } else {
                info.extras.putLong(CHANGE_PAUSE_KEY, CHANGE_PAUSE)
            }
        }

        /** What a view says: its name, or the texts in it. */
        fun words(view: View): String {
            val name = view.contentDescription ?: (view as? TextView)?.text

            if (name != null) return name.toString()
            val parts = (view as? ViewGroup)?.let { group -> (0 until group.childCount).map { words(group.getChildAt(it)) } }

            return parts.orEmpty().filter(String::isNotBlank).joinToString(" ")
        }

        /**
         * Has TalkBack say [words] that the window of [view] shows where it does not listen. Android would
         * rather have an app show its words than announce them, which is why this is deprecated.
         */
        @Suppress("DEPRECATION")
        fun announce(
            view: View,
            words: CharSequence?,
        ) = view.rootView.announceForAccessibility(words)

        /**
         * Whether a text is a stop of its own. TalkBack joins the texts of a container that is directly inside
         * a scrolling view, which would read a whole section of a page in one go. It would stop at an empty text
         * as well, without a word or with a guess at what is on the screen there.
         */
        fun standsAlone(text: View): Boolean {
            if (Build.VERSION.SDK_INT < 29 || words(text).isBlank()) return false
            val around = generateSequence(text.parent as? View) { it.parent as? View }.toList()

            return around.any { it.accessibilityDelegate is AriaDelegate } &&
                around.none { it.isClickable || it.isScreenReaderFocusable }
        }

        /** `AccessibilityNodeInfoCompat` stores the role's name here for every version of TalkBack. */
        const val ROLE_DESCRIPTION = "AccessibilityNodeInfo.roleDescription"

        /** In milliseconds. Android sends one change of a view twice within a few of them. */
        const val CHANGE_PAUSE = 100L

        /** In milliseconds. TalkBack takes a moment to follow focus, and says the control before what comes next. */
        const val FOCUS_PAUSE = 400L

        /** Where Android's support library puts that before Android 14. */
        const val CHANGE_PAUSE_KEY =
            "androidx.view.accessibility.AccessibilityNodeInfoCompat.MIN_DURATION_BETWEEN_CONTENT_CHANGES_KEY"

        // `AccessibilityNodeInfo.CHECKED_STATE_PARTIAL`, `EXPANDED_STATE_COLLAPSED` and `EXPANDED_STATE_FULL`.
        const val CHECKED_PARTIAL = 2
        const val EXPANDED_COLLAPSED = 1
        const val EXPANDED_FULL = 3

        /** The classes TalkBack reads as on or off. */
        val TOGGLES = setOf("android.widget.Switch", "android.widget.ToggleButton")
        const val RADIO = "android.widget.RadioButton"

        /**
         * Roles that no class of Android's stands for. `ComponentLabels` holds an app's own words, and these are
         * its defaults.
         */
        val ROLE_WORDS = mapOf("link" to "Link", "tab" to "Tab")

        /** Roles that take a view's own meaning away. */
        val IGNORED = setOf("none", "presentation")

        val PANES = setOf("dialog", "alertdialog")

        /** Roles whose items TalkBack counts. */
        val COLLECTIONS = setOf("list", "listbox", "menu", "menubar", "radiogroup", "tablist", "tree", "feed")

        val TABLES = setOf("table", "grid", "treegrid")
        val HEADERS = setOf("columnheader", "rowheader")
        val CELLS = HEADERS + setOf("cell", "gridcell")

        /** Parts of a list or a table that TalkBack stops at once, for all the text in them. */
        val ITEMS = CELLS + setOf("listitem", "treeitem")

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
                // What Material's tabs say they are. TalkBack doesn't count the tabs of a `TabWidget`.
                "tablist" to "HorizontalScrollView",
                "textbox" to "EditText",
                "tree" to "ListView",
                "treegrid" to "GridView",
                "treeitem" to "Button",
            )
    }
}
