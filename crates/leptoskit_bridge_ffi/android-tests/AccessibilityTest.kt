package dev.leptoskit.mobile

import android.os.Build
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.FrameLayout
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** What TalkBack finds of the roles, states and live regions an app declares. */
class AccessibilityTest {
    private class Scene {
        val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
        val events = mutableListOf<Int>()
        val renderer = NativeWidgetRenderer(root, { _, kind, _ -> events.add(kind) })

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

    @Test
    fun aListCountsItsItems() =
        scene {
            create(1, "view", """{"aria":{"role":"tablist"}}""")
            for (id in 2L..4L) {
                create(id, "pressable", """{"accessibility_label":"Tab $id","aria":{"role":"tab","aria_selected":${id == 3L}}}""", 1)
            }
            val list = root.getChildAt(0) as ViewGroup
            assertEquals(3, info(list).collectionInfo.columnCount)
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
