package dev.leptoskit.mobile

import android.os.Build
import android.text.Spanned
import android.text.style.LocaleSpan
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.FrameLayout
import android.widget.RadioButton
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/** What TalkBack finds of the roles, states and live regions an app declares. */
class AccessibilityTest {
    private class Scene {
        val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
        val events = mutableListOf<Int>()
        val payloads = mutableListOf<String>()
        val renderer =
            NativeWidgetRenderer(root, { _, kind, payload ->
                events.add(kind)
                payloads.add(payload)
            })

        fun create(
            id: Long,
            kind: String,
            props: String,
            parent: Long? = null,
        ) {
            val create = RenderMutation.Create(id, kind, parse(props))
            val changes = if (parent == null) listOf(create) else listOf(create, RenderMutation.InsertChild(parent, id, Int.MAX_VALUE))
            renderer.render(RenderBatch(if (parent == null) id else null, changes))
        }

        fun delete(id: Long) = renderer.render(RenderBatch(null, listOf(RenderMutation.Delete(id))))

        fun update(
            id: Long,
            props: String,
        ) = renderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(id, parse(props)))))

        private fun parse(props: String) = WidgetProps.fromJson(JSONObject(props))
    }

    private fun scene(block: Scene.() -> Unit) = InstrumentationRegistry.getInstrumentation().runOnMainSync { Scene().block() }

    private fun info(view: View): AccessibilityNodeInfo {
        @Suppress("DEPRECATION")
        val info = AccessibilityNodeInfo.obtain(view)
        view.onInitializeAccessibilityNodeInfo(info)

        return info
    }

    private fun AccessibilityNodeInfo.offers(action: AccessibilityNodeInfo.AccessibilityAction) = actionList.contains(action)

    @Test
    fun aPressableIsAButtonUntilItsRoleSaysOtherwise() =
        scene {
            create(1, "pressable", """{"accessibility_label":"Docs"}""")
            val press = root.getChildAt(0)
            assertEquals("android.widget.Button", press.accessibilityClassName)
            update(1, """{"accessibility_label":"Docs","aria":{"role":"checkbox","aria_checked":"true"}}""")
            assertEquals("android.widget.CheckBox", info(press).className)
            assertTrue(info(press).isChecked)
            update(1, """{"accessibility_label":"Docs"}""")
            assertEquals("android.widget.Button", press.accessibilityClassName)
            assertFalse(info(press).isCheckable)
        }

    @Test
    fun aClosedControlCanBeExpandedAndAnOpenOneCollapsed() =
        scene {
            val expand = AccessibilityNodeInfo.AccessibilityAction.ACTION_EXPAND
            val collapse = AccessibilityNodeInfo.AccessibilityAction.ACTION_COLLAPSE
            create(1, "pressable", """{"accessibility_label":"More","aria":{"aria_expanded":false}}""")
            val press = root.getChildAt(0)
            assertTrue(info(press).offers(expand) && !info(press).offers(collapse))
            assertTrue(press.performAccessibilityAction(AccessibilityNodeInfo.ACTION_EXPAND, null))
            assertEquals("expanding presses it", listOf(0), events)

            update(1, """{"accessibility_label":"More","aria":{"aria_expanded":true}}""")
            assertTrue(info(press).offers(collapse) && !info(press).offers(expand))

            update(1, """{"accessibility_label":"More","enabled":false,"aria":{"aria_expanded":true}}""")
            assertFalse(press.performAccessibilityAction(AccessibilityNodeInfo.ACTION_COLLAPSE, null))
            assertEquals(listOf(0), events)

            update(1, """{"accessibility_label":"More"}""")
            assertFalse(info(press).offers(collapse) || info(press).offers(expand))
        }

    @Test
    fun statesReachTalkBack() =
        scene {
            create(1, "pressable", """{"accessibility_label":"Bold","aria":{"aria_pressed":"true","aria_description":"Ctrl B"}}""")
            val press = root.getChildAt(0)
            info(press).let {
                assertEquals("android.widget.ToggleButton", it.className)
                assertTrue(it.isCheckable && it.isChecked)
                assertEquals("Ctrl B", if (Build.VERSION.SDK_INT >= 28) it.tooltipText else it.hintText)
            }
            update(1, """{"accessibility_label":"Home","aria":{"role":"link","aria_current":"page"}}""")
            assertTrue("the current page is the selected one", info(press).isSelected)
            update(1, """{"accessibility_label":"Wi-Fi","aria":{"role":"switch"}}""")
            assertTrue("a switch is off until told", info(press).isCheckable && !info(press).isChecked)

            if (Build.VERSION.SDK_INT >= 30) {
                assertEquals("OFF", info(press).stateDescription.toString())
                val native = RadioButton(root.context)
                for (checked in listOf(false, true)) {
                    native.isChecked = checked
                    update(1, """{"accessibility_label":"Week","aria":{"role":"radio","aria_checked":"$checked"}}""")
                    assertEquals("in the words of Android's own", native.stateDescription, info(press).stateDescription)
                }
                update(1, """{"accessibility_label":"Rating","aria":{"aria_value_text":"4 of 5"}}""")
                assertEquals("4 of 5", info(press).stateDescription)
            }

            create(2, "text_input", """{"accessibility_label":"Email","aria":{"aria_invalid":"true","aria_read_only":true}}""", null)
            val field = root.getChildAt(root.childCount - 1)
            assertTrue(info(field).isContentInvalid)
            assertFalse(info(field).isEditable)
        }

    @Test
    fun aNativeSwitchKeepsItsOwnState() =
        scene {
            create(1, "switch", """{"accessibility_label":"Wi-Fi","checked":true,"aria":{"role":"switch","aria_description":"Home"}}""")
            assertTrue(info(root.getChildAt(0)).isChecked)
        }

    @Test
    fun aHalfTickedBoxSaysSo() =
        scene {
            fun props(
                checked: Boolean,
                mixed: Boolean,
            ) = """{"accessibility_label":"All","checked":$checked,"extra":{"indeterminate":{"Bool":$mixed},""" +
                """"mixed_label":{"Str":"Partially checked"}}}"""
            create(1, "checkbox", props(checked = true, mixed = true))
            val box = root.getChildAt(0) as NativeCheckBox
            assertTrue(box.mixed)
            assertFalse(info(box).isChecked)

            if (Build.VERSION.SDK_INT >= 30) assertEquals("Partially checked", info(box).stateDescription)
            val drawn = android.graphics.Bitmap.createBitmap(64, 64, android.graphics.Bitmap.Config.ARGB_8888)
            box.layout(0, 0, 64, 64)
            box.draw(android.graphics.Canvas(drawn))
            box.performClick()
            assertEquals("it is on under the line, so a press turns it off", """{"checked":false}""", payloads.last())

            update(1, props(checked = true, mixed = false))
            assertFalse(box.mixed)
            assertTrue(info(box).isChecked)

            if (Build.VERSION.SDK_INT >= 30) assertFalse(info(box).stateDescription == "Partially checked")

            val words = """"extra":{"mixed_label":{"Str":"Partly"}}"""
            create(2, "pressable", """{"accessibility_label":"Mute","aria":{"aria_pressed":"mixed"},$words}""")

            if (Build.VERSION.SDK_INT >= 30) assertEquals("Partly", info(root.getChildAt(1)).stateDescription)
        }

    @Test
    fun liveRegionsAndHiddenContentAreTakenBack() =
        scene {
            create(1, "view", """{"aria":{"role":"status","aria_live":"polite"}}""")
            val view = root.getChildAt(0)
            assertEquals(View.ACCESSIBILITY_LIVE_REGION_POLITE, view.accessibilityLiveRegion)
            update(1, """{"aria":{"aria_hidden":true}}""")
            assertEquals(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS, view.importantForAccessibility)
            assertEquals(View.ACCESSIBILITY_LIVE_REGION_NONE, view.accessibilityLiveRegion)
            update(1, "{}")
            assertEquals(View.IMPORTANT_FOR_ACCESSIBILITY_AUTO, view.importantForAccessibility)
        }

    /** TalkBack may otherwise leave out what the same view has to say for half a minute. */
    @Test
    fun newsAndWhatAPressDidAreSaidEveryTime() =
        scene {
            create(1, "text", """{"text":"3 suggestions","aria":{"aria_live":"polite"}}""")
            create(2, "pressable", """{"accessibility_label":"Mute"}""")
            create(3, "text", """{"text":"12:04:31"}""")
            val pauses = (0 until 3).map { info(root.getChildAt(it)) }.map(::pause)
            assertEquals(listOf(NativeAccessibility.CHANGE_PAUSE, NativeAccessibility.CHANGE_PAUSE, 0L), pauses)
        }

    /** As on the web: a screen that opens with a status line doesn't read it out. */
    @Test
    fun aStatusIsNewsOnceItsTextChanges() =
        scene {
            fun live(id: Int) = info(root.getChildAt(id)).liveRegion

            fun status(text: String) = """{"text":"$text","aria":{"role":"status","aria_live":"polite"}}"""
            create(1, "text", status("Saving"))
            assertEquals(View.ACCESSIBILITY_LIVE_REGION_NONE, live(0))
            update(1, status("Saved"))
            assertEquals(View.ACCESSIBILITY_LIVE_REGION_POLITE, live(0))
            update(1, status("Saving"))
            assertEquals(View.ACCESSIBILITY_LIVE_REGION_POLITE, live(0))

            val text = root.getChildAt(0)
            delete(1)
            create(2, "text", status("Saving"))
            assertSame("made from the last page's text", text, root.getChildAt(0))
            assertEquals("another page opens with it", View.ACCESSIBILITY_LIVE_REGION_NONE, live(0))

            create(3, "text", """{"text":"Payment failed","aria":{"role":"alert","aria_live":"assertive"}}""")
            assertEquals(View.ACCESSIBILITY_LIVE_REGION_ASSERTIVE, live(1))
        }

    /** A box that suggests has the count inside, and the suggestion the arrow keys are on as its name. */
    @Test
    fun aRegionWithANameSaysThat() =
        scene {
            val region = """"aria":{"role":"status","aria_live":"polite"}"""
            create(1, "view", "{$region}")
            create(2, "text", """{"text":"Suggestions: 3"}""", 1)
            assertNull(info(root.getChildAt(0)).contentDescription)
            update(1, """{"accessibility_label":"Copenhagen, Capital",$region}""")
            assertEquals("Copenhagen, Capital", info(root.getChildAt(0)).contentDescription)
        }

    /** A list of toasts keeps such a text for what comes next, and TalkBack stopped at it without a word. */
    @Test
    fun anEmptyTextIsNoStop() =
        scene {
            if (Build.VERSION.SDK_INT < 29) return@scene
            create(1, "view", """{"aria":{"role":"status","aria_live":"polite"}}""")
            create(2, "text", """{"text":""}""", 1)
            val text = (root.getChildAt(0) as ViewGroup).getChildAt(0)
            assertFalse(info(text).isScreenReaderFocusable)
            update(2, """{"text":"Saved"}""")
            assertTrue(info(text).isScreenReaderFocusable)
        }

    private fun pause(info: AccessibilityNodeInfo): Long =
        if (Build.VERSION.SDK_INT >= 34) {
            info.minDurationBetweenContentChanges.toMillis()
        } else {
            info.extras.getLong(NativeAccessibility.CHANGE_PAUSE_KEY)
        }

    /** Android 14 and older look past a view that is not marked, whatever its role. */
    @Test
    fun whatTheAppDescribesIsAlwaysFound() =
        scene {
            create(1, "text", """{"text":"Settings","aria":{"role":"heading"}}""")
            val text = root.getChildAt(0)
            assertEquals(View.IMPORTANT_FOR_ACCESSIBILITY_YES, text.importantForAccessibility)
            update(1, """{"text":"Settings"}""")
            assertTrue("a reused text is still a text", text.isImportantForAccessibility)

            create(2, "view", """{"aria":{"role":"list"}}""")
            val list = root.getChildAt(1)
            assertEquals(View.IMPORTANT_FOR_ACCESSIBILITY_YES, list.importantForAccessibility)
            update(2, "{}")
            assertFalse("a plain container is looked past", list.isImportantForAccessibility)
        }

    /** The renderer keeps the texts of a page that goes for the next one. */
    @Test
    fun aReusedTextIsWhatItsNewPageSays() =
        scene {
            val heading = """{"text":"Settings","aria":{"role":"heading"}}"""
            create(1, "text", heading)
            val text = root.getChildAt(0)

            fun next(
                id: Long,
                props: String,
            ) {
                delete(id - 1)
                create(id, "text", props)
                assertSame("made from the last page's text", text, root.getChildAt(0))
            }

            next(2, heading)
            assertTrue(info(text).isHeading)
            next(3, """{"text":"3","aria":{"role":"img","aria_label":"Unread"}}""")
            assertEquals("android.widget.ImageView", info(text).className)
            next(4, """{"text":"3"}""")
            assertFalse(info(text).className == "android.widget.ImageView")
            next(5, heading)
            assertTrue(info(text).isHeading)
        }

    @Test
    fun aNamedGroupKeepsWhatIsInsideIt() =
        scene {
            for (role in listOf(""","aria":{"role":"group"}""", "")) {
                val named = """{"accessibility_label":"Weather"$role}"""
                root.removeAllViews()
                create(1, "view", named)
                val group = root.getChildAt(0) as ViewGroup
                assertEquals("alone, its name is all there is", "Weather", info(group).contentDescription)
                create(2, "text", """{"text":"Snow"}""", 1)
                assertNull(info(group).contentDescription)
                if (Build.VERSION.SDK_INT >= 34) assertEquals("Weather", info(group).containerTitle)
                if (Build.VERSION.SDK_INT >= 29) assertTrue(info(group.getChildAt(0)).isScreenReaderFocusable)
            }

            create(3, "pressable", """{"accessibility_label":"Weather"}""")
            create(4, "text", """{"text":"Snow"}""", 3)
            val press = root.getChildAt(1) as ViewGroup
            assertEquals("Weather", press.contentDescription)
            assertFalse(info(press.getChildAt(0)).isScreenReaderFocusable)

            create(5, "view", """{"aria":{"role":"list"}}""")
            create(6, "view", """{"aria":{"role":"listitem"}}""", 5)
            create(7, "text", """{"text":"Milk"}""", 6)
            val item = (root.getChildAt(2) as ViewGroup).getChildAt(0) as ViewGroup
            if (Build.VERSION.SDK_INT >= 28) assertTrue("an item is one stop", item.isScreenReaderFocusable)
            assertFalse(info(item.getChildAt(0)).isScreenReaderFocusable)
        }

    @Test
    fun aPopoverIsCalledByItsName() =
        scene {
            create(1, "view", "{}")
            create(2, "popover", """{"accessibility_label":"Sort by","overlay":{"open":false,"anchor":"sort"}}""", parent = 1)
            val overlay = (root.getChildAt(0) as ViewGroup).getChildAt(0) as NativeOverlayView
            assertEquals("Sort by", overlay.content.accessibilityPaneTitle)
            assertFalse(overlay.hint)
            update(2, """{"aria":{"role":"tooltip"},"overlay":{"open":false,"anchor":"sort"}}""")
            assertNull("A hint is announced instead", overlay.content.accessibilityPaneTitle)
            assertTrue(overlay.hint)
        }

    @Test
    fun aPopoverIsCalledByTheMenuItHolds() =
        scene {
            create(1, "view", "{}")
            create(2, "popover", """{"overlay":{"open":false,"anchor":"account"}}""", 1)
            val overlay = (root.getChildAt(0) as ViewGroup).getChildAt(0) as NativeOverlayView
            assertNull(overlay.title())
            create(3, "view", "{}", 2)
            create(4, "view", """{"accessibility_label":"Account","aria":{"role":"menu"}}""", 3)
            create(5, "pressable", """{"accessibility_label":"Log out","aria":{"role":"menuitem"}}""", 4)
            assertEquals("Account", overlay.title())
            create(6, "view", "{}", 3)
            assertNull("it holds more than the menu", overlay.title())
            update(2, """{"accessibility_label":"You","overlay":{"open":false,"anchor":"account"}}""")
            assertEquals("You", overlay.title())
        }

    @Test
    fun whatIsAnnouncedIsWhatTheRegionShows() =
        scene {
            create(1, "view", """{"aria":{"role":"alert","aria_live":"assertive"}}""")
            assertEquals("", NativeAccessibility.words(root.getChildAt(0)))
            create(2, "text", """{"text":"Connection lost"}""", 1)
            create(3, "view", """{"accessibility_label":"Try again"}""", 1)
            create(4, "text", """{"text":"Retry"}""", 3)
            assertEquals("Connection lost Try again", NativeAccessibility.words(root.getChildAt(0)))
        }

    @Test
    fun whatAnAlertSaysIsNoStateOfIt() {
        fun aria(text: String) = JSONObject("""{"role":"alert","aria_live":"assertive","aria_live_text":"$text"}""")

        // A second event would stop TalkBack before it has read the first.
        assertEquals(WidgetAria.fromJson(aria("No problem yet")), WidgetAria.fromJson(aria("Connection lost")))
    }

    @Test
    fun aFieldSaysItsName() =
        scene {
            create(1, "text_input", """{"accessibility_label":"Email","placeholder":"name@example.com","value":""}""")
            val field = root.getChildAt(0)
            info(field).let {
                assertEquals("Email, name@example.com", it.text.toString())
                assertTrue(it.isShowingHintText)
                assertNull(it.contentDescription)
            }
            update(1, """{"accessibility_label":"Email","placeholder":"name@example.com","value":"ada@example.com"}""")
            info(field).let {
                assertEquals("ada@example.com", it.text.toString())
                assertEquals("Email", it.hintText)
                assertFalse(it.isShowingHintText)
            }
            assertEquals("typing goes on at the end", 15, (field as android.widget.EditText).selectionStart)
            // One with suggestions is a drop-down list to TalkBack, which would say an empty one's name twice.
            update(1, """{"accessibility_label":"City","value":"","aria":{"role":"combobox"}}""")
            info(field).let {
                assertEquals("City", it.text.toString())
                assertNull(it.hintText)
            }
            update(1, """{"accessibility_label":"City","value":"Oslo","aria":{"role":"combobox"}}""")
            info(field).let {
                assertEquals("Oslo", it.text.toString())
                assertEquals("City", it.hintText)
            }
        }

    @Test
    fun wordsCarryTheLanguageAroundThem() =
        scene {
            fun language(words: CharSequence?) =
                (words as? Spanned)
                    ?.getSpans(0, words.length, LocaleSpan::class.java)
                    ?.singleOrNull()
                    ?.locale
                    ?.toLanguageTag()

            create(1, "view", """{"extra":{"lang":{"Str":"ar"}}}""")
            create(2, "text", """{"text":"مرحبا"}""", 1)
            create(3, "text_input", """{"accessibility_label":"الاسم"}""", 1)
            create(4, "text", """{"text":"Per aspera","extra":{"lang":{"Str":"la"}}}""", 1)
            create(5, "switch", """{"accessibility_label":"صوت","checked":true}""", 1)
            val page = root.getChildAt(0) as ViewGroup
            assertEquals("ar", language(info(page.getChildAt(0)).text))
            // A field's name goes in its hint.
            assertEquals("ar", language(info(page.getChildAt(1)).hintText))
            assertEquals("la", language(info(page.getChildAt(2)).text))

            if (Build.VERSION.SDK_INT >= 30) {
                assertNull("on and off are Android's words", language(info(page.getChildAt(3)).stateDescription))
            }
            update(1, """{"extra":{"lang":{"Str":"fa"}}}""")
            assertEquals("fa", language(info(page.getChildAt(0)).text))
            update(1, "{}")
            assertNull(language(info(page.getChildAt(0)).text))
        }

    @Test
    fun aLinkAndATabHaveAWord() =
        scene {
            fun word(view: View) = info(view).extras.getCharSequence(NativeAccessibility.ROLE_DESCRIPTION)?.toString()

            create(1, "pressable", """{"accessibility_label":"Docs","aria":{"role":"link"}}""")
            val press = root.getChildAt(0)
            assertEquals("Link", word(press))
            update(1, """{"accessibility_label":"Docs","aria":{"role":"tab"},"extra":{"role_label":{"Str":"Onglet"}}}""")
            assertEquals("Onglet", word(press))
            update(1, """{"accessibility_label":"Docs","aria":{"role":"button"}}""")
            assertNull(word(press))
        }

    @Test
    fun aListCountsItsItems() =
        scene {
            create(1, "view", """{"aria":{"role":"tablist"}}""")
            for (id in 2L..4L) {
                create(id, "pressable", """{"accessibility_label":"Tab $id","aria":{"role":"tab","aria_selected":${id == 3L}}}""", 1)
            }
            val list = root.getChildAt(0) as ViewGroup
            assertEquals(3, info(list).collectionInfo.columnCount)
            // TalkBack doesn't count what is in a TabWidget.
            assertEquals("android.widget.HorizontalScrollView", info(list).className)
            val second = info(list.getChildAt(1))
            assertEquals(1, second.collectionItemInfo.columnIndex)
            assertTrue(second.isSelected)

            update(2, """{"accessibility_label":"Tab","aria":{"role":"tab","aria_pos_in_set":5,"aria_set_size":9}}""")
            assertEquals("a list that shows some of its items knows the rest", 9, info(list).collectionInfo.columnCount)
            assertEquals(4, info(list.getChildAt(0)).collectionItemInfo.columnIndex)
        }

    @Test
    fun aTableCountsItsRowsAndColumns() =
        scene {
            create(1, "view", """{"aria":{"role":"table"}}""")
            create(2, "view", """{"aria":{"role":"row"}}""", 1)
            create(3, "view", """{"accessibility_label":"Name","aria":{"role":"columnheader"}}""", 2)
            create(4, "text", """{"text":"Moons","aria":{"role":"columnheader"}}""", 2)
            // The rows of a long table are in a group, each in a box that places it.
            create(5, "view", """{"aria":{"role":"rowgroup"}}""", 1)
            create(6, "view", """{"aria":{"role":"presentation"}}""", 5)
            create(7, "view", """{"aria":{"role":"row"}}""", 6)
            create(8, "view", """{"aria":{"role":"cell"}}""", 7)
            create(9, "view", """{"aria":{"role":"cell"}}""", 7)
            val table = root.getChildAt(0) as ViewGroup
            assertEquals(2, info(table).collectionInfo.rowCount)
            assertEquals(2, info(table).collectionInfo.columnCount)
            val header = info((table.getChildAt(0) as ViewGroup).getChildAt(1)).collectionItemInfo
            assertEquals(listOf(0, 1), listOf(header.rowIndex, header.columnIndex))
            create(10, "pressable", """{"accessibility_label":"Sort"}""", 3)
            if (Build.VERSION.SDK_INT >= 34) {
                assertNull("a cell is no group", info((table.getChildAt(0) as ViewGroup).getChildAt(0)).containerTitle)
            }
            @Suppress("DEPRECATION")
            assertTrue(header.isHeading)
            val placed = (table.getChildAt(1) as ViewGroup).getChildAt(0) as ViewGroup
            val cell = (placed.getChildAt(0) as ViewGroup).getChildAt(1)
            val item = info(cell).collectionItemInfo
            assertEquals(listOf(1, 1), listOf(item.rowIndex, item.columnIndex))
            @Suppress("DEPRECATION")
            assertFalse(item.isHeading)

            update(1, """{"aria":{"role":"table","aria_extra":{"aria-rowcount":"50001"}}}""")
            update(7, """{"aria":{"role":"row","aria_extra":{"aria-rowindex":"1002"}}}""")
            assertEquals("a table that shows some of its rows knows the rest", 50001, info(table).collectionInfo.rowCount)
            assertEquals(1001, info(cell).collectionItemInfo.rowIndex)
        }

    @Test
    fun aLabelledImageIsOneStopAndADialogIsAPane() =
        scene {
            if (Build.VERSION.SDK_INT < 28) return@scene
            create(1, "view", """{"accessibility_label":"4 of 5 stars","aria":{"role":"img"}}""")
            val view = root.getChildAt(0)
            assertTrue(view.isScreenReaderFocusable)
            update(1, """{"accessibility_label":"Delete?","aria":{"role":"alertdialog"}}""")
            assertFalse(view.isScreenReaderFocusable)
            assertEquals("Delete?", view.accessibilityPaneTitle)
            update(1, "{}")
            assertNull(view.accessibilityPaneTitle)
        }
}
