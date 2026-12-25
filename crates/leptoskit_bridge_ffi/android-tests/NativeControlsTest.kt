package dev.leptoskit.mobile

import android.content.Intent
import android.graphics.Rect
import android.os.SystemClock
import android.text.InputType
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.widget.CompoundButton
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.ProgressBar
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Assume.assumeNotNull
import org.junit.Test

/** Exercises the same renderer generated APKs use, with real Android controls. */
class NativeControlsTest {
    private fun onMain(block: () -> Unit) {
        InstrumentationRegistry.getInstrumentation().runOnMainSync(block)
    }

    @Test
    fun togglesEmitGuestPayloadsAndReconciliationIsSilent() =
        onMain {
            for (kind in listOf("switch", "checkbox", "radio")) {
                val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
                val events = mutableListOf<Pair<Int, String>>()
                val renderer = NativeWidgetRenderer(root, { _, kind, payload -> events.add(kind to payload) })
                renderer.render(RenderBatch(1, listOf(RenderMutation.Create(1, kind, props("{\"checked\":false}")))))
                val control = root.getChildAt(0) as CompoundButton
                assertTrue(events.isEmpty())
                control.performClick()
                assertEquals(listOf(6 to "{\"checked\":true}"), events)
                assertFalse("Unacknowledged changes must not override guest state", control.isChecked)

                events.clear()
                renderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(1, props("{\"checked\":true}")))))
                assertTrue(events.isEmpty())
                control.performClick()

                if (kind == "radio") {
                    assertTrue(control.isChecked)
                    assertTrue(events.isEmpty())
                } else {
                    assertEquals(listOf(6 to "{\"checked\":false}"), events)
                }

                renderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(1, props("{\"checked\":false,\"enabled\":false}")))))
                assertFalse(control.isEnabled)

                if (kind != "switch") {
                    control.layout(0, 0, 40, 40)
                    val bitmap = android.graphics.Bitmap.createBitmap(40, 40, android.graphics.Bitmap.Config.ARGB_8888)
                    control.draw(android.graphics.Canvas(bitmap))
                    assertTrue(checkNotNull(control.buttonDrawable).bounds.right <= control.width)
                    assertTrue(checkNotNull(control.buttonDrawable).bounds.bottom <= control.height)
                    bitmap.recycle()
                }
            }
        }

    @Test
    fun sliderMapsRangeAndStepsAndProgressCanStop() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val events = mutableListOf<String>()
            val renderer = NativeWidgetRenderer(root, { _, _, payload -> events.add(payload) })
            renderer.render(
                RenderBatch(
                    1,
                    listOf(
                        RenderMutation.Create(
                            1,
                            "slider",
                            props(
                                """
            {"slider":{"min":10,"max":20,"value":14,"step":2},"accessibility_label":"Volume"}
        """,
                            ),
                        ),
                    ),
                ),
            )
            val slider = root.getChildAt(0) as NativeSlider
            assertEquals(4000, slider.progress)
            assertEquals(16.0, slider.proposedValue(5500), 0.0)
            assertEquals(20.0, slider.proposedValue(10000), 0.0)
            assertTrue(events.isEmpty())
            val arguments =
                android.os.Bundle().apply {
                    putFloat(android.view.accessibility.AccessibilityNodeInfo.ACTION_ARGUMENT_PROGRESS_VALUE, 8000f)
                }
            assertTrue(
                slider.performAccessibilityAction(
                    android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction.ACTION_SET_PROGRESS.id,
                    arguments,
                ),
            )
            assertEquals(18.0, JSONObject(events.single()).getDouble("value"), 0.0)
            if (android.os.Build.VERSION.SDK_INT >= 30) assertEquals("14", slider.stateDescription)

            // A step is longer than the twentieth Android would move by, and rounds back to where it was.
            events.clear()
            renderer.render(
                RenderBatch(
                    null,
                    listOf(RenderMutation.UpdateProps(1, props("""{"slider":{"min":0,"max":100,"value":50,"step":10}}"""))),
                ),
            )
            val scroll = android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_BACKWARD
            assertTrue(slider.performAccessibilityAction(scroll.id, null))
            assertEquals(40.0, JSONObject(events.single()).getDouble("value"), 0.0)
            val progressRoot = FrameLayout(root.context)
            val progressRenderer = NativeWidgetRenderer(progressRoot, { _, _, _ -> fail("Progress is not interactive") })
            progressRenderer.render(
                RenderBatch(
                    1,
                    listOf(RenderMutation.Create(1, "linear_progress_indicator", props("{\"progress\":{\"determinate\":0.6}}"))),
                ),
            )
            val progress = progressRoot.getChildAt(0) as ProgressBar
            assertFalse(progress.isIndeterminate)
            assertEquals(6000, progress.progress)
            progressRenderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(1, props("{\"running\":false}")))))
            assertTrue(progress.isIndeterminate)
            assertEquals(View.INVISIBLE, progress.visibility)
        }

    private fun picture() = android.graphics.Bitmap.createBitmap(4, 4, android.graphics.Bitmap.Config.ARGB_8888)

    private fun bitmap(image: ImageView) = (image.drawable as? android.graphics.drawable.BitmapDrawable)?.bitmap

    /** An image view of the renderer's, and what gives it a source. */
    private fun imageView(): Pair<ImageView, (String) -> Unit> {
        val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
        val renderer = NativeWidgetRenderer(root, { _, _, _ -> fail("A picture is not interactive") })
        renderer.render(RenderBatch(1, listOf(RenderMutation.Create(1, "image", WidgetProps()))))

        return root.getChildAt(0) as ImageView to { source ->
            renderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(1, WidgetProps(source = source)))))
        }
    }

    @Test
    fun aPictureInAFileShowsByItsPathOrItsUrl() =
        onMain {
            val (image, show) = imageView()
            val file = java.io.File(image.context.cacheDir, "a kite.png")
            val picture = picture()

            try {
                file.outputStream().use { picture.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }

                for (source in listOf(file.path, "${android.net.Uri.fromFile(file)}")) {
                    image.setImageDrawable(null)
                    show(source)
                    assertNotNull(source, bitmap(image))
                }
            } finally {
                file.delete()
            }
        }

    @Test
    fun anUnreadablePictureStopsOnlyADebugBuild() =
        onMain {
            val (image, show) = imageView()
            val app = image.context.applicationInfo
            val flags = app.flags
            val debuggable = android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE

            try {
                app.flags = flags and debuggable.inv()

                for (source in listOf(
                    "file:///missing/kite.png",
                    "/missing/kite.png",
                    "https://example.com/kite.png",
                    "data:image/png;base64,AAAA",
                    "asset://missing.png",
                    "asset://../kite.png",
                )) {
                    image.setImageBitmap(picture())
                    show(source)
                    assertNull(source, bitmap(image))
                }

                app.flags = flags or debuggable
                assertTrue(runCatching { show("file:///missing/kite.png") }.isFailure)
            } finally {
                app.flags = flags
            }
        }

    @Test
    fun aSelectChoosesNothingByItself() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val events = mutableListOf<String>()
            val renderer = NativeWidgetRenderer(root, { _, _, payload -> events.add(payload) })
            val options =
                """[{"value":"no","label":"Norway","group":"Europe"},{"value":"ng","label":"Nigeria","group":"Africa"},""" +
                    """{"value":"aq","label":"Antarctica","group":"Africa","disabled":true}]"""
            val unchosen = props("""{"placeholder":"Pick one","select_options":$options}""")
            renderer.render(RenderBatch(1, listOf(RenderMutation.Create(1, "select", unchosen))))
            val select = root.getChildAt(0) as NativeSelectSpinner

            fun lines() = (0 until select.adapter.count).map(select.adapter::getItem)

            assertEquals(listOf("Pick one", "Europe", "Norway", "Africa", "Nigeria", "Antarctica"), lines())
            val open = lines().filterIndexed { line, _ -> (select.adapter as android.widget.ListAdapter).isEnabled(line) }
            assertEquals(listOf("Norway", "Nigeria"), open)
            assertEquals("Pick one", select.selectedItem)
            assertTrue("$events", events.isEmpty())

            // Neither a heading nor an option that is off can be chosen.
            select.setSelection(3)
            select.setSelection(5)
            assertTrue("$events", events.isEmpty())
            select.setSelection(4)
            assertEquals(listOf("ng"), events)
            assertEquals("The app has not taken it yet", "Pick one", select.selectedItem)

            val chosen = props("""{"value":"ng","select_options":$options}""")
            renderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(1, chosen))))
            assertEquals("Nigeria", select.selectedItem)
            assertEquals("Nigeria", select.stateDescription)

            fun mark(line: Int) =
                (select.adapter as android.widget.SpinnerAdapter)
                    .getDropDownView(line, null, root)
                    .let { it as android.widget.CheckedTextView }
                    .checkMarkDrawable
            assertNull("a heading cannot be chosen", mark(0))
            assertNotNull("an option shows whether it is", mark(1))
            assertEquals(5, select.adapter.count)
            assertEquals(listOf("ng"), events)
        }

    @Test
    fun aColorPickerShowsAndProposesAColor() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val events = mutableListOf<String>()
            val renderer = NativeWidgetRenderer(root, { _, _, payload -> events.add(payload) })
            val ink = props("""{"accessibility_label":"Ink","value":"#2563EB"}""")
            renderer.render(RenderBatch(1, listOf(RenderMutation.Create(1, "color_picker", ink))))
            val button = root.getChildAt(0) as NativeColorButton
            assertEquals("#2563eb", button.value)
            assertEquals("Ink", button.contentDescription)
            assertEquals("the color is not written on it", "", button.text.toString())
            if (android.os.Build.VERSION.SDK_INT >= 30) assertEquals("#2563eb", button.stateDescription)
            assertTrue("$events", events.isEmpty())

            assertEquals("#aabbcc", NativeColorButton.normalize(" abc "))
            assertNull(NativeColorButton.normalize("#12345"))
            assertNull(NativeColorButton.normalize("red123"))
            for (color in NativeColorButton.PALETTE) assertEquals(color, NativeColorButton.normalize(color))
        }

    @Test
    fun aLowFieldStillShowsItsText() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val renderer = NativeWidgetRenderer(root, { _, _, _ -> })

            for (kind in listOf("text_input", "password_input", "number_input")) {
                root.removeAllViews()
                renderer.render(RenderBatch(1, listOf(RenderMutation.Create(1, kind, WidgetProps(value = "Oslo")))))
                val field = root.getChildAt(0) as EditText
                assertEquals(kind, 0, field.paddingTop + field.paddingBottom)
            }
        }

    @Test
    fun aControlTurnedOffHandsFocusToTheNearestOne() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val renderer = NativeWidgetRenderer(root, { _, _, _ -> })
            val off = props("""{"enabled":false}""")
            renderer.render(
                RenderBatch(
                    1,
                    listOf(
                        RenderMutation.Create(1, "view", WidgetProps()),
                        RenderMutation.Create(2, "button", WidgetProps()),
                        RenderMutation.Create(3, "view", WidgetProps()),
                        RenderMutation.Create(4, "button", off),
                        RenderMutation.Create(5, "button", WidgetProps()),
                        RenderMutation.InsertChild(1, 2, 0),
                        RenderMutation.InsertChild(1, 3, 1),
                        RenderMutation.InsertChild(3, 4, 0),
                        RenderMutation.InsertChild(3, 5, 1),
                        RenderMutation.Create(6, "button", WidgetProps()),
                        RenderMutation.InsertChild(3, 6, 2),
                        RenderMutation.UpdateLayout(1, 0.0, 0.0, 300.0, 300.0),
                        RenderMutation.UpdateLayout(2, 0.0, 0.0, 100.0, 50.0),
                        RenderMutation.UpdateLayout(3, 0.0, 200.0, 300.0, 50.0),
                        RenderMutation.UpdateLayout(4, 0.0, 0.0, 100.0, 50.0),
                        RenderMutation.UpdateLayout(5, 200.0, 0.0, 100.0, 50.0),
                        // Nearer, but on the next line.
                        RenderMutation.UpdateLayout(6, 200.0, 50.0, 100.0, 50.0),
                    ),
                ),
            )
            root.measure(
                View.MeasureSpec.makeMeasureSpec(1000, View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(1000, View.MeasureSpec.EXACTLY),
            )
            root.layout(0, 0, 1000, 1000)
            val page = root.getChildAt(0) as FrameLayout
            val pager = page.getChildAt(1) as FrameLayout
            val (previous, next) = pager.getChildAt(0) to pager.getChildAt(1)
            // As with a keyboard: a button takes no focus from a touch.
            for (button in listOf(page.getChildAt(0), previous, next, pager.getChildAt(2))) button.isFocusableInTouchMode = true
            assertTrue(next.requestFocus())
            renderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(5, off), RenderMutation.UpdateProps(4, WidgetProps()))))
            assertTrue("Previous page is beside it", previous.isFocused)
            assertFalse(next.isEnabled)

            renderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(4, off), RenderMutation.UpdateProps(4, WidgetProps()))))
            assertTrue("off and on again", previous.isFocused && previous.isEnabled)

            val all = listOf(2L, 4L, 6L).map { RenderMutation.UpdateProps(it, off) }
            renderer.render(RenderBatch(null, all))
            assertFalse("nothing else is on", previous.isFocused || previous.isEnabled)
        }

    @Test
    fun rightToLeftPagesStayWhereLayoutPutThem() =
        onMain {
            val context = InstrumentationRegistry.getInstrumentation().targetContext
            // As every generated app's manifest says.
            context.applicationInfo.flags = context.applicationInfo.flags or android.content.pm.ApplicationInfo.FLAG_SUPPORTS_RTL
            val root = FrameLayout(context)
            val renderer = NativeWidgetRenderer(root, { _, _, _ -> })
            val rtl = props("""{"direction":"Rtl"}""")
            renderer.render(
                RenderBatch(
                    1,
                    listOf(
                        RenderMutation.Create(1, "view", rtl),
                        RenderMutation.Create(2, "view", rtl),
                        RenderMutation.InsertChild(1, 2, 0),
                        RenderMutation.UpdateLayout(1, 0.0, 0.0, 300.0, 100.0),
                        RenderMutation.UpdateLayout(2, 40.0, 10.0, 100.0, 20.0),
                    ),
                ),
            )
            val page = root.getChildAt(0) as FrameLayout
            val density = root.resources.displayMetrics.density
            root.measure(
                View.MeasureSpec.makeMeasureSpec((300 * density).toInt(), View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec((100 * density).toInt(), View.MeasureSpec.EXACTLY),
            )
            root.layout(0, 0, root.measuredWidth, root.measuredHeight)
            assertEquals(View.LAYOUT_DIRECTION_RTL, page.layoutDirection)
            assertEquals((40 * density).toInt(), page.getChildAt(0).left)
        }

    @Test
    fun outsideTouchAndSubmitClearFocusWithoutSwallowingPresses() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val events = mutableListOf<Int>()
            val renderer = NativeWidgetRenderer(root, { _, kind, _ -> events.add(kind) })
            renderer.render(
                RenderBatch(
                    1,
                    listOf(
                        RenderMutation.Create(1, "view", WidgetProps()),
                        RenderMutation.Create(2, "text_input", WidgetProps(value = "hello")),
                        RenderMutation.InsertChild(1, 2, 0),
                    ),
                ),
            )
            val editor = (root.getChildAt(0) as FrameLayout).getChildAt(0) as EditText
            editor.isFocusableInTouchMode = true
            assertTrue(editor.requestFocus())
            events.clear()
            val down = MotionEvent.obtain(0, 0, MotionEvent.ACTION_DOWN, 200f, 200f, 0)
            dismissEditorOutside(root, down)
            down.recycle()
            assertFalse(editor.hasFocus())
            assertEquals(listOf(4), events)
            assertTrue(editor.requestFocus())
            events.clear()
            editor.onEditorAction(EditorInfo.IME_ACTION_DONE)
            assertFalse(editor.hasFocus())
            assertEquals(listOf(4, 2), events)
        }

    /** TalkBack would follow focus to the root, and read out the whole page. A keyboard's Tab would start over. */
    @Test
    fun enterStaysInTheFieldForTalkBackAndAKeyboard() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val events = mutableListOf<Int>()
            val renderer = NativeWidgetRenderer(root, { _, kind, _ -> events.add(kind) })
            renderer.render(RenderBatch(1, listOf(RenderMutation.Create(1, "text_input", WidgetProps(value = "hello")))))
            val editor = root.getChildAt(0) as EditText
            editor.isFocusableInTouchMode = true
            assertTrue(editor.requestFocus())
            events.clear()
            editor.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ENTER))
            editor.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ENTER))
            assertTrue(editor.hasFocus())
            assertEquals(listOf(2), events)

            renderer.explored = { true }
            editor.onEditorAction(EditorInfo.IME_ACTION_DONE)
            assertTrue(editor.hasFocus())
            assertEquals(listOf(2, 2), events)
        }

    @Test
    fun nextMovesToPasswordWithoutSubmitting() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val events = mutableListOf<Int>()
            val renderer = NativeWidgetRenderer(root, { _, kind, _ -> events.add(kind) })
            renderer.render(
                RenderBatch(
                    1,
                    listOf(
                        RenderMutation.Create(1, "view", WidgetProps()),
                        RenderMutation.Create(2, "text_input", WidgetProps()),
                        RenderMutation.Create(3, "password_input", WidgetProps()),
                        RenderMutation.InsertChild(1, 2, 0),
                        RenderMutation.InsertChild(1, 3, 1),
                    ),
                ),
            )
            val content = root.getChildAt(0) as FrameLayout
            val email = content.getChildAt(0) as EditText
            val password = content.getChildAt(1) as EditText
            assertEquals(EditorInfo.IME_ACTION_NEXT, email.imeOptions)
            assertEquals(EditorInfo.IME_ACTION_DONE, password.imeOptions)
            assertTrue(email.requestFocus())
            events.clear()
            email.onEditorAction(EditorInfo.IME_ACTION_NEXT)
            assertTrue(password.hasFocus())
            assertFalse(events.contains(2))
            assertTrue(email.requestFocus())
            events.clear()
            email.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ENTER))
            email.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ENTER))
            assertTrue(password.hasFocus())
            assertFalse(events.contains(2))
        }

    /** The guest's answer to a letter puts the field's own text back, which made the return key "Done" again. */
    @Test
    fun theReturnKeyKeepsItsNameWhileTyping() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val renderer = NativeWidgetRenderer(root, { _, _, _ -> })
            renderer.render(
                RenderBatch(
                    1,
                    listOf(
                        RenderMutation.Create(1, "view", WidgetProps()),
                        RenderMutation.Create(2, "text_input", WidgetProps(value = "")),
                        RenderMutation.Create(3, "text_input", WidgetProps(value = "", submitLabel = "search")),
                        RenderMutation.Create(4, "text_input", WidgetProps(value = "")),
                        RenderMutation.InsertChild(1, 2, 0),
                        RenderMutation.InsertChild(1, 3, 1),
                        RenderMutation.InsertChild(1, 4, 2),
                    ),
                ),
            )
            val fields = (root.getChildAt(0) as FrameLayout).let { content -> (0..2).map { content.getChildAt(it) as EditText } }
            val names = listOf(EditorInfo.IME_ACTION_NEXT, EditorInfo.IME_ACTION_SEARCH, EditorInfo.IME_ACTION_DONE)
            assertEquals(names, fields.map { it.imeOptions })
            fields.forEach { it.setText("a") }
            renderer.settleEdits()
            assertEquals(names, fields.map { it.imeOptions })
        }

    @Test
    fun typedTextStaysUntilTheGuestAnswers() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val events = mutableListOf<Pair<Int, String>>()
            val renderer = NativeWidgetRenderer(root, { _, kind, text -> events.add(kind to text) }, answersLater = true)
            renderer.render(RenderBatch(1, listOf(RenderMutation.Create(1, "text_input", WidgetProps(value = "")))))
            val field = root.getChildAt(0) as EditText
            field.isFocusableInTouchMode = true
            assertTrue(field.requestFocus())
            events.clear()

            fun type(text: String) = field.text.insert(field.selectionEnd, text)

            fun answer(value: String?) =
                renderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(1, WidgetProps(value = value)))))

            fun shows(
                text: String,
                cursor: Int,
            ) {
                assertEquals(text, field.text.toString())
                assertEquals(cursor, field.selectionEnd)
            }

            type("h")
            shows("h", 1)
            type("e")
            shows("he", 2)
            assertEquals(listOf(1 to "h", 1 to "he"), events)
            // The answer to the first letter arrives after the second was typed.
            answer("h")
            shows("he", 2)
            answer("he")
            renderer.settleEdits()
            shows("he", 2)

            // The guest writes capitals, and spaces its text.
            type("y")
            answer("H E Y")
            renderer.settleEdits()
            shows("H E Y", 5)

            // It refuses a letter typed in the middle: no new value, and the cursor goes back.
            field.setSelection(3)
            type("x")
            shows("H Ex Y", 4)
            renderer.settleEdits()
            shows("H E Y", 3)

            // It empties the field, as sending a message does.
            type("!")
            answer("")
            renderer.settleEdits()
            shows("", 0)

            // A field without a value keeps what was typed.
            answer(null)
            type("mine")
            renderer.settleEdits()
            shows("mine", 4)
        }

    /** The app may show something else after each letter, without ever giving the field a value. */
    @Test
    fun aFieldWithoutAValueKeepsWhatThePersonTyped() =
        onMain {
            for (kind in listOf("text_input", "password_input", "text_area")) {
                val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
                val renderer = NativeWidgetRenderer(root, { _, _, _ -> })
                renderer.render(RenderBatch(1, listOf(RenderMutation.Create(1, kind, WidgetProps()))))
                val field = root.getChildAt(0) as EditText

                fun shows(
                    text: String,
                    props: WidgetProps,
                ) {
                    renderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(1, props))))
                    assertEquals(kind, text, field.text.toString())
                }

                field.text.insert(0, "hi")
                shows("hi", WidgetProps(placeholder = "Your name"))
                shows("Ada", WidgetProps(value = "Ada"))
                // The app takes its value away, so the field starts empty.
                shows("", WidgetProps())
            }
        }

    @Test
    fun aNumberFieldAsksForDigits() =
        onMain {
            fun field(
                kind: String,
                props: WidgetProps,
            ): EditText {
                val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
                NativeWidgetRenderer(root, { _, _, _ -> }).render(RenderBatch(1, listOf(RenderMutation.Create(1, kind, props))))

                return root.getChildAt(0) as EditText
            }

            val number = field("number_input", WidgetProps(value = "-1.5"))
            assertEquals(InputType.TYPE_CLASS_NUMBER, number.inputType and InputType.TYPE_MASK_CLASS)
            assertEquals("-1.5", number.text.toString())
            // Letters of a real keyboard don't get in.
            val empty = field("number_input", WidgetProps())
            empty.text.append("o2")
            assertEquals("2", empty.text.toString())
            assertEquals(InputType.TYPE_CLASS_PHONE, field("number_input", WidgetProps(keyboard = "phone")).inputType)
            val day = field("text_input", WidgetProps(keyboard = "date", value = "2026-12-24"))
            assertEquals(InputType.TYPE_CLASS_DATETIME, day.inputType and InputType.TYPE_MASK_CLASS)
            assertEquals("2026-12-24", day.text.toString())
            assertEquals(InputType.TYPE_CLASS_TEXT, field("text_input", WidgetProps()).inputType)
        }

    @Test
    fun aTextAreaKeepsEnterForANewLine() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val events = mutableListOf<Pair<Int, String>>()
            val renderer = NativeWidgetRenderer(root, { _, kind, text -> events.add(kind to text) })
            renderer.render(
                RenderBatch(
                    1,
                    listOf(
                        RenderMutation.Create(1, "view", WidgetProps()),
                        RenderMutation.Create(2, "text_input", WidgetProps()),
                        RenderMutation.Create(3, "text_area", WidgetProps(value = "one\ntwo")),
                        RenderMutation.InsertChild(1, 2, 0),
                        RenderMutation.InsertChild(1, 3, 1),
                    ),
                ),
            )
            val content = root.getChildAt(0) as FrameLayout
            val line = content.getChildAt(0) as EditText
            val area = content.getChildAt(1) as EditText
            assertEquals("one\ntwo", area.text.toString())
            assertTrue(area.inputType and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0)
            // The field before it still moves on to it; the area itself names no action.
            assertEquals(EditorInfo.IME_ACTION_NEXT, line.imeOptions)
            assertEquals(EditorInfo.IME_FLAG_NO_ENTER_ACTION, area.imeOptions)
            events.clear()
            area.setText("one\ntwo\nthree")
            assertEquals(listOf(1 to "one\ntwo\nthree"), events)
        }

    @Test
    fun anUnknownKindStaysInTheTree() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            // A trailing lambda binds canvasChanged, which left event missing.
            val renderer = NativeWidgetRenderer(root, { _, _, _ -> })
            renderer.render(
                RenderBatch(
                    1,
                    listOf(
                        RenderMutation.Create(1, "view", WidgetProps()),
                        RenderMutation.Create(2, "custom:chart", WidgetProps()),
                        RenderMutation.InsertChild(1, 2, 0),
                    ),
                ),
            )
            assertEquals(1, root.childCount)
            val parent = root.getChildAt(0) as android.view.ViewGroup
            assertEquals(1, parent.childCount)
        }

    @Test
    fun aFocusRequestMovesFocusOnce() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val renderer = NativeWidgetRenderer(root, { _, _, _ -> })
            renderer.render(
                RenderBatch(
                    1,
                    listOf(
                        RenderMutation.Create(1, "view", WidgetProps()),
                        RenderMutation.Create(2, "text_input", WidgetProps()),
                        RenderMutation.Create(3, "text_input", WidgetProps()),
                        RenderMutation.InsertChild(1, 2, 0),
                        RenderMutation.InsertChild(1, 3, 1),
                    ),
                ),
            )
            val content = root.getChildAt(0) as FrameLayout
            val email = content.getChildAt(0) as EditText
            val code = content.getChildAt(1) as EditText
            assertFalse(code.isFocused)

            renderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(3, props("""{"focus_request":7}""")))))
            assertTrue(code.isFocused)

            // The person moves on, and a later change to the field leaves them there.
            email.requestFocus()
            renderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(3, props("""{"value":"12"}""")))))
            assertTrue(email.isFocused)
            assertFalse(code.isFocused)
        }

    /** A key goes to the app first, at the field with focus, and one the app takes ends there. */
    @Test
    fun aKeyTheAppTakesNeverReachesTheField() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val presses = mutableListOf<Triple<Long, String, Boolean>>()
            var taken = ""
            val renderer =
                NativeWidgetRenderer(root, { _, _, _ -> }, key = { node, press, typing ->
                    val name = JSONObject(press).getString("key")
                    presses.add(Triple(node, name, typing))
                    name == taken
                })
            renderer.render(
                RenderBatch(
                    1,
                    listOf(
                        RenderMutation.Create(1, "view", WidgetProps()),
                        RenderMutation.Create(2, "text_input", WidgetProps()),
                        RenderMutation.Create(3, "popover", props("""{"overlay":{"open":true,"anchor":"menu"}}""")),
                        RenderMutation.InsertChild(1, 2, 0),
                        RenderMutation.InsertChild(1, 3, 1),
                    ),
                ),
            )
            val content = root.getChildAt(0) as FrameLayout
            val field = content.getChildAt(0) as EditText
            val overlay = content.getChildAt(1) as NativeOverlayView

            fun press(
                code: Int,
                state: Int = 0,
            ): List<Boolean> =
                listOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP).map { action ->
                    renderer.handleKeyEvent(root, KeyEvent(0, 0, action, code, 0, state))
                }

            // Nothing has focus, so the key goes to the root.
            assertEquals(listOf(false, false), press(KeyEvent.KEYCODE_ESCAPE))
            assertEquals(listOf(Triple(1L, "Escape", false)), presses)

            presses.clear()
            assertTrue(field.requestFocus())
            assertEquals(listOf(false, false), press(KeyEvent.KEYCODE_A))
            assertEquals(listOf(false, false), press(KeyEvent.KEYCODE_K, KeyEvent.META_CTRL_ON))
            taken = "ArrowDown"
            assertEquals("The field sees neither the press nor its release", listOf(true, true), press(KeyEvent.KEYCODE_DPAD_DOWN))
            assertEquals(listOf(false, false), press(KeyEvent.KEYCODE_F5))
            assertEquals(
                listOf(Triple(2L, "a", true), Triple(2L, "k", false), Triple(2L, "ArrowDown", false), Triple(2L, "F5", false)),
                presses,
            )

            // An overlay has a window of its own, and its keys come from there.
            presses.clear()
            assertTrue(overlay.content.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_DOWN)))
            assertFalse(overlay.content.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ESCAPE)))
            assertEquals(listOf(Triple(3L, "ArrowDown", false), Triple(3L, "Escape", false)), presses)
        }

    @Test
    fun anOverlayKeepsItsPlaceAndWaitsForAWindow() =
        onMain {
            val root = FrameLayout(InstrumentationRegistry.getInstrumentation().targetContext)
            val events = mutableListOf<Int>()
            val renderer = NativeWidgetRenderer(root, { _, kind, _ -> events.add(kind) })
            renderer.render(
                RenderBatch(
                    1,
                    listOf(
                        RenderMutation.Create(1, "view", WidgetProps()),
                        RenderMutation.Create(2, "modal", props("""{"overlay":{"open":true}}""")),
                        RenderMutation.Create(3, "view", WidgetProps()),
                        RenderMutation.Create(4, "popover", props("""{"overlay":{"open":false,"anchor":"menu"}}""")),
                        RenderMutation.Create(5, "view", WidgetProps()),
                        RenderMutation.InsertChild(1, 2, 0),
                        RenderMutation.InsertChild(2, 3, 0),
                        RenderMutation.InsertChild(1, 4, 1),
                        RenderMutation.InsertChild(1, 5, 2),
                    ),
                ),
            )
            val content = root.getChildAt(0) as FrameLayout
            // Each overlay holds a place, so the view after them is still the third child.
            assertEquals(3, content.childCount)
            val modal = content.getChildAt(0) as NativeOverlayView
            val popover = content.getChildAt(1) as NativeOverlayView
            assertEquals(View.GONE, modal.visibility)
            assertEquals(0, modal.childCount)
            assertEquals(1, modal.content.childCount)
            assertEquals(0, popover.content.childCount)
            assertTrue(checkNotNull(modal.state).open)
            assertFalse(checkNotNull(popover.state).open)
            // A popup window takes what the popover holds, which must have no parent by then.
            assertNull(popover.content.parent)
            assertFalse("No popover leaves focus in this window", renderer.dismissPopover())

            // The root is in no window, so an open overlay has nowhere to show and nothing asks to close.
            assertFalse(modal.showing)
            assertFalse(popover.showing)
            renderer.render(RenderBatch(null, listOf(RenderMutation.UpdateProps(4, props("""{"overlay":{"open":true}}""")))))
            assertFalse(popover.showing)
            renderer.render(RenderBatch(null, listOf(RenderMutation.RemoveChild(1, 2), RenderMutation.Delete(2))))
            assertEquals(2, content.childCount)
            assertTrue(events.isEmpty())
        }

    @Test
    fun aPopoverOpensWhereThePersonCanSeeIt() {
        val page = Rect(0, 80, 400, 380)
        val anchor = Rect(100, 200, 180, 220)

        fun OverlayPlacement.at(
            anchor: Rect,
            height: Int = 30,
            visible: Rect = page,
            rtl: Boolean = false,
            isAbove: Boolean? = null,
        ) = corner(anchor, 40, height, visible, rtl, isAbove).let { it.x to it.y }

        assertEquals(100 to 220, OverlayPlacement.BELOW_START.at(anchor))
        assertEquals(120 to 220, OverlayPlacement.BELOW.at(anchor))
        assertEquals(140 to 220, OverlayPlacement.BELOW_END.at(anchor))
        assertEquals(100 to 170, OverlayPlacement.ABOVE_START.at(anchor))
        assertEquals(140 to 170, OverlayPlacement.ABOVE_START.at(anchor, rtl = true))
        assertEquals(120 to 170, OverlayPlacement.ABOVE.at(anchor, rtl = true))

        // The on-screen keyboard covers what is below 260: the list opens above its field.
        val typing = Rect(0, 80, 400, 260)
        assertEquals(100 to 100, OverlayPlacement.BELOW_START.at(anchor, height = 100, visible = typing))
        // It gets shorter as the person types, and stays above until it no longer fits there.
        assertEquals(100 to 190, OverlayPlacement.BELOW_START.at(anchor, height = 10, visible = typing, isAbove = true))
        assertEquals(100 to 220, OverlayPlacement.BELOW_START.at(anchor, height = 130, isAbove = true))
        // There is no room above either, so it is moved up until all of it shows.
        assertEquals(100 to 120, OverlayPlacement.BELOW_START.at(anchor, height = 140, visible = typing))
        assertEquals(360 to 120, OverlayPlacement.BELOW_START.at(Rect(380, 100, 420, 120), visible = typing))

        assertEquals(OverlayPlacement.ABOVE_END, props("""{"overlay":{"open":true,"placement":"above_end"}}""").overlay?.placement)
        assertEquals(OverlayPlacement.BELOW_START, props("""{"overlay":{"open":true}}""").overlay?.placement)
    }

    /**
     * With TalkBack on, Android says that a double tap was at 0, 0, wherever it was. A hint asked to close because
     * of it, and the button the tap pressed opened it again.
     */
    @Test
    fun aDoubleTapPressesWhatTalkBackIsOn() =
        onMain {
            val context = InstrumentationRegistry.getInstrumentation().targetContext

            class Read(
                var read: Boolean,
            ) : View(context) {
                override fun isAccessibilityFocused() = read
            }
            val button = Read(true)
            val option = Read(false)
            val elsewhere = MotionEvent.obtain(0, 0, MotionEvent.ACTION_OUTSIDE, 0f, 0f, 0)
            val hint = NativeOverlayView(context, true) {}
            hint.anchor = FrameLayout(context).apply { addView(button) }
            hint.content.addView(option)

            assertTrue("The button closes its hint itself", hint.isForAnchor(elsewhere, explored = true))
            assertFalse("Without TalkBack the place of the touch counts", hint.isForAnchor(elsewhere, explored = false))
            button.read = false
            assertFalse("Pressing anything else closes the hint", hint.isForAnchor(elsewhere, explored = true))
            option.read = true
            assertTrue("A press in a list is not beside it", hint.isForAnchor(elsewhere, explored = true))
        }

    /** Needs real windows and real touches, so it is left out where the app can't be started. */
    @Test
    fun aPressOnAFieldLeavesItsListOpen() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val app = instrumentation.targetContext
        val launch = app.packageManager.getLaunchIntentForPackage(app.packageName)
        assumeNotNull(launch)
        val activity = instrumentation.startActivitySync(checkNotNull(launch).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        val asked = mutableListOf<Long>()
        val root = FrameLayout(activity)

        fun place(
            id: Long,
            top: Double,
            height: Double,
        ) = RenderMutation.UpdateLayout(id, 20.0, top, 200.0, height)

        onMain {
            activity.addContentView(root, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
            NativeWidgetRenderer(root, { id, _, _ -> asked.add(id) }).render(
                RenderBatch(
                    1,
                    listOf(
                        RenderMutation.Create(1, "view", props("""{"background_color":"#ffffffff"}""")),
                        RenderMutation.Create(2, "button", props("""{"id":"city","text":"City"}""")),
                        RenderMutation.Create(
                            3,
                            "popover",
                            props("""{"aria":{"role":"tooltip"},"overlay":{"open":true,"anchor":"city"}}"""),
                        ),
                        RenderMutation.Create(4, "text", props("""{"text":"Copenhagen"}""")),
                        RenderMutation.InsertChild(1, 2, 0),
                        RenderMutation.InsertChild(1, 3, 1),
                        RenderMutation.InsertChild(3, 4, 0),
                        RenderMutation.UpdateLayout(1, 0.0, 0.0, 320.0, 600.0),
                        place(2, 200.0, 48.0),
                        place(3, 248.0, 80.0),
                        place(4, 0.0, 20.0),
                    ),
                ),
            )
        }
        instrumentation.waitForIdleSync()
        val page = root.getChildAt(0) as ViewGroup
        val popover = page.getChildAt(1) as NativeOverlayView

        fun press(
            x: Float,
            y: Float,
        ) {
            val start = SystemClock.uptimeMillis()

            for (action in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)) {
                instrumentation.sendPointerSync(MotionEvent.obtain(start, SystemClock.uptimeMillis(), action, x, y, 0))
            }
            instrumentation.waitForIdleSync()
        }
        val corner = IntArray(2)
        val listed = IntArray(2)

        onMain {
            assertTrue("The list shows", popover.showing)
            page.getChildAt(0).getLocationOnScreen(corner)
            popover.content.getLocationOnScreen(listed)
            // As Android does to a window that hangs from a view, with the page moved up for the keyboard.
            checkNotNull(popover.popup).update(0, 0, -1, -1)
            root.requestLayout()
        }
        instrumentation.waitForIdleSync()
        onMain {
            val now = IntArray(2).also(popover.content::getLocationOnScreen)
            assertEquals("The list is back beside its field", listed.toList(), now.toList())
        }
        press(corner[0] + 20f, corner[1] + 20f)
        onMain {
            assertTrue("The control answers a press on it", 2L in asked)
            assertFalse("which does not ask to close the list", 3L in asked)
            assertTrue("and leaves it open", popover.showing)
        }
        press(corner[0] + 20f, corner[1] / 2f)
        onMain {
            assertTrue("A press elsewhere asks", 3L in asked)
            assertTrue("and the app closes it", popover.showing)
            activity.finish()
        }
    }

    private fun props(json: String) = WidgetProps.fromJson(JSONObject(json))
}
