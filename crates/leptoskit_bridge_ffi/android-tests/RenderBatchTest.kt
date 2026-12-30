package dev.leptoskit.mobile

import android.util.Base64
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * The binary render transaction decodes to what the JSON one does, for the
 * fixture the Rust encoder's tests write: every typed property, properties
 * sent in the JSON form, and every kind of mutation.
 */
class RenderBatchTest {
    private val binary = Base64.decode(RENDER_TRANSACTION_BINARY, Base64.DEFAULT)

    @Test
    fun decodesWhatTheJsonTransactionDecodes() {
        val expected = RenderBatch.fromJson(JSONObject(RENDER_TRANSACTION_JSON))
        val decoded = RenderBatch.fromBinary(binary)

        assertEquals(expected.root, decoded.root)
        assertEquals(expected.mutations.map(::describe), decoded.mutations.map(::describe))
    }

    /** Spans the typed form has no room for, such as a link, arrive in the JSON form. */
    @Test
    fun readsSpansSentAsJson() {
        val json = """{"spans":[{"text":"Read ","font_weight":"bold"},{"text":"more","color":4278190335,"href":"/more"}]}"""
        val rest = json.toByteArray()
        val transaction = ByteBuffer.allocate(29 + rest.size).order(ByteOrder.LITTLE_ENDIAN)
        transaction.put("LKB1".toByteArray()).putLong(-1).putInt(1)
        transaction
            .put(2)
            .putInt(7)
            .putInt(1 shl 31)
            .putInt(rest.size)
            .put(rest)
        val update = RenderBatch.fromBinary(transaction.array()).mutations.single() as RenderMutation.UpdateProps

        assertEquals(
            listOf(TextSpan("Read ", fontWeight = "bold"), TextSpan("more", color = 0xff0000ff)),
            update.props.spans,
        )
    }

    @Test
    fun rejectsATruncatedTransaction() {
        for (length in listOf(0, 3, 12, 16, binary.size / 2, binary.size - 1)) {
            assertThrows(Exception::class.java) { RenderBatch.fromBinary(binary.copyOf(length)) }
        }
    }

    private fun describe(mutation: RenderMutation): String =
        when (mutation) {
            is RenderMutation.Create -> {
                "create ${mutation.id} ${mutation.kind} ${describe(mutation.props)}"
            }

            is RenderMutation.UpdateProps -> {
                "props ${mutation.id} ${describe(mutation.props)}"
            }

            is RenderMutation.UpdateLayout -> {
                "layout ${mutation.id} ${mutation.x} ${mutation.y} ${mutation.width} ${mutation.height}"
            }

            is RenderMutation.InsertChild -> {
                "insert ${mutation.parent} ${mutation.child} ${mutation.index}"
            }

            is RenderMutation.RemoveChild -> {
                "remove ${mutation.parent} ${mutation.child}"
            }

            is RenderMutation.Delete -> {
                "delete ${mutation.id}"
            }
        }

    /**
     * Typed fields as they are; of the rest, only properties no typed field
     * carries. The scroll offset is typed, read from the rest, so its JSON,
     * whose key order differs between the two forms, is left out. The
     * transform and animation compare as the data classes both forms decode.
     */
    private fun describe(props: WidgetProps): String {
        val typed =
            listOf(
                props.text,
                props.source,
                props.placeholder,
                props.value,
                props.accessibilityLabel,
                props.color,
                props.background,
                props.borderColor,
                props.enabled,
                props.hidden,
                props.clip,
                props.cornerRadius,
                props.borderWidth,
                props.opacity,
                props.fontSize,
                props.fontWeight,
                props.textAlign,
                props.scrollOffset,
                props.transform,
                props.animation,
                props.direction,
                props.italic,
                props.lineHeight,
                props.fontFamily,
                props.checked,
                props.running,
                props.borderWidths,
                props.contentInsets,
                props.spans,
                props.name,
                props.focused,
                props.focusRequest,
                props.overlay,
                props.slider,
                props.progress,
                props.readOnly,
                props.maxLength,
                props.autocorrect,
                props.autocomplete,
                props.keyboard,
                props.capitalize,
                props.submitLabel,
                props.aria,
            )
        val rest = props.rest
        val others =
            rest
                ?.keys()
                ?.asSequence()
                ?.filter { it !in TYPED_KEYS && !rest.isNull(it) }
                ?.sorted()
                ?.joinToString { "$it=${rest.get(it)}" }

        return "$typed {${others.orEmpty()}}"
    }

    private companion object {
        val TYPED_KEYS =
            setOf(
                "text",
                "source",
                "placeholder",
                "value",
                "accessibility_label",
                "color",
                "background",
                "border_color",
                "enabled",
                "hidden",
                "clip",
                "corner_radius",
                "border_width",
                "opacity",
                "font_size",
                "font_weight",
                "text_align",
                "scroll_offset",
                "transform",
                "animation",
                "direction",
                "italic",
                "line_height",
                "font_family",
                "checked",
                "running",
                "border_widths",
                "content_insets",
                "spans",
                "id",
                "focused",
                "focus_request",
                "overlay",
                "slider",
                "progress",
                "read_only",
                "max_length",
                "autocorrect",
                "autocomplete",
                "keyboard",
                "capitalize",
                "submit_label",
                "aria",
            )
    }
}
