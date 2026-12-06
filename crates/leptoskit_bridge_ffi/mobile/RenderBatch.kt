package dev.leptoskit.mobile

import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * One widget's properties, as both render transaction forms carry them. The
 * renderer applies the typed fields to every view; [rest] holds any other
 * property that is set, such as a drawing or ARIA state, in the JSON form.
 */
internal class WidgetProps(
    val text: String? = null,
    val source: String? = null,
    val placeholder: String? = null,
    val value: String? = null,
    val accessibilityLabel: String? = null,
    /** RGBA, eight bits a channel. */
    val color: Long? = null,
    val background: Long? = null,
    val borderColor: Long? = null,
    val enabled: Boolean? = null,
    val hidden: Boolean? = null,
    val clip: Boolean? = null,
    val cornerRadius: Double? = null,
    val borderWidth: Double? = null,
    val opacity: Double? = null,
    val fontSize: Double? = null,
    val fontWeight: String? = null,
    val textAlign: String? = null,
    val transform: MotionTransform? = null,
    val animation: MotionAnimation? = null,
    val direction: String? = null,
    val italic: Boolean = false,
    val lineHeight: Double? = null,
    val fontFamily: Int? = null,
    val checked: Boolean? = null,
    val running: Boolean? = null,
    val borderWidths: BorderWidths? = null,
    val spans: List<TextSpan>? = null,
    val rest: JSONObject? = null,
) {
    /** What a text field holds, as HTML's `autocomplete`; it travels in [rest]. */
    val autocomplete: String? = rest?.takeUnless { it.isNull("autocomplete") }?.getString("autocomplete")

    /** The scene a `Scene3d` shows; it travels in [rest]. */
    val scene3d: Long? = rest?.takeUnless { it.isNull("scene3d") }?.getLong("scene3d")

    /** The 2D GPU canvas a `Canvas` shows; it travels in [rest]. */
    val canvas: Long? = rest?.takeUnless { it.isNull("canvas") }?.getLong("canvas")

    /** The player a `Video` shows; it travels in [rest]. */
    val video: Long? = rest?.takeUnless { it.isNull("video") }?.getLong("video")

    /** The session a `Camera` shows; it travels in [rest]. */
    val camera: Long? = rest?.takeUnless { it.isNull("camera") }?.getLong("camera")

    /** The session a `Map` shows; it travels in [rest]. */
    val map: Long? = rest?.takeUnless { it.isNull("map") }?.getLong("map")

    /** The session a `LivePhoto` shows; it travels in [rest]. */
    val livePhoto: Long? = rest?.takeUnless { it.isNull("live_photo") }?.getLong("live_photo")

    /**
     * The serial of a one-shot focus request, as `Element::focus_on` makes
     * it. It travels in [rest], only in the batch that makes the request.
     */
    val focusRequest: Long? = rest?.takeUnless { it.isNull("focus_request") }?.getLong("focus_request")

    /** The `id` the app gave the element; it travels in [rest]. */
    val name: String? = rest?.takeUnless { it.isNull("id") }?.getString("id")

    /** Whether a `Modal` or `Popover` is showing; it travels in [rest]. */
    val overlay: OverlayState? = rest?.optJSONObject("overlay")?.let(OverlayState::fromJson)

    /** Where a scroll view's content is scrolled to; it travels in [rest]. */
    val scrollOffset: ScrollOffset? = rest?.optJSONObject("scroll_offset")?.let(ScrollOffset::fromJson)

    /** Options for a native `Select` widget; it travels in [rest]. */
    val selectOptions: List<SelectOption>? =
        rest?.optJSONArray("select_options")?.let { array ->
            List(array.length()) { index -> SelectOption.fromJson(array.getJSONObject(index)) }
        }

    /** Whether the layout and text writing direction is right-to-left. */
    val isRtl: Boolean get() = direction == "Rtl"

    companion object {
        /** Missing and JSON-null properties are both unset. */
        fun fromJson(props: JSONObject): WidgetProps {
            fun string(key: String) = if (props.isNull(key)) null else props.getString(key)

            fun long(key: String) = if (props.isNull(key)) null else props.getLong(key)

            fun double(key: String) = if (props.isNull(key)) null else props.getDouble(key)

            fun boolean(key: String) = if (props.isNull(key)) null else props.getBoolean(key)

            val fontSize = double("font_size")
            val lineHeight =
                props
                    .optJSONObject("line_height")
                    ?.let { height ->
                        when {
                            height.has("relative") -> height.getDouble("relative") * (fontSize ?: 14.0)
                            height.has("fixed") -> height.getDouble("fixed")
                            else -> null
                        }
                    }?.takeIf { it.isFinite() && it > 0 }
            val fontFamily =
                props
                    .optJSONObject("font_family")
                    ?.takeIf { it.has("declared") }
                    ?.getInt("declared")
            val borderWidths = props.optJSONObject("border_widths")?.let(BorderWidths::fromJson)
            val spans =
                props.optJSONArray("spans")?.let { array ->
                    List(array.length()) { index -> TextSpan.fromJson(array.getJSONObject(index)) }
                }

            return WidgetProps(
                text = string("text"),
                source = string("source"),
                placeholder = string("placeholder"),
                value = string("value"),
                accessibilityLabel = string("accessibility_label"),
                color = long("color"),
                background = long("background"),
                borderColor = long("border_color"),
                enabled = boolean("enabled"),
                hidden = boolean("hidden"),
                clip = boolean("clip"),
                cornerRadius = double("corner_radius"),
                borderWidth = double("border_width"),
                opacity = double("opacity"),
                fontSize = fontSize,
                fontWeight = string("font_weight"),
                textAlign = string("text_align"),
                transform = props.optJSONObject("transform")?.let(MotionTransform::fromJson),
                animation = props.optJSONObject("animation")?.let(MotionAnimation::fromJson),
                direction = string("direction"),
                italic = boolean("italic") ?: false,
                lineHeight = lineHeight,
                fontFamily = fontFamily,
                checked = boolean("checked"),
                running = boolean("running"),
                borderWidths = borderWidths,
                spans = spans,
                rest = props,
            )
        }
    }
}

/** Per-edge border widths, matching `BorderWidths`. */
internal data class BorderWidths(
    val top: Double,
    val right: Double,
    val bottom: Double,
    val left: Double,
) {
    val isUniform: Boolean get() = top == right && right == bottom && bottom == left
    val any: Boolean get() = top > 0 || right > 0 || bottom > 0 || left > 0

    companion object {
        fun fromJson(obj: JSONObject) =
            BorderWidths(
                obj.getDouble("top"),
                obj.getDouble("right"),
                obj.getDouble("bottom"),
                obj.getDouble("left"),
            )
    }
}

/** One inline styled run of text, matching `TextSpan`. */
internal data class TextSpan(
    val text: String,
    val color: Long? = null,
    val background: Long? = null,
    val fontWeight: String? = null,
    val italic: Boolean? = null,
) {
    companion object {
        fun fromJson(obj: JSONObject) =
            TextSpan(
                text = obj.getString("text"),
                color = if (obj.isNull("color")) null else obj.getLong("color"),
                background = if (obj.isNull("background")) null else obj.getLong("background"),
                fontWeight = if (obj.isNull("font_weight")) null else obj.getString("font_weight"),
                italic = if (obj.isNull("italic")) null else obj.getBoolean("italic"),
            )
    }
}

/** One selectable option for a native `Select` widget. */
internal data class SelectOption(
    val value: String,
    val label: String,
    val disabled: Boolean = false,
) {
    companion object {
        fun fromJson(obj: JSONObject) =
            SelectOption(
                value = obj.getString("value"),
                label = obj.getString("label"),
                disabled = obj.optBoolean("disabled", false),
            )
    }
}

/** Where a scroll view's content is scrolled to, in layout units, as `Element::scroll_offset` sets it. */
internal data class ScrollOffset(
    val x: Double,
    val y: Double,
    val animated: Boolean,
) {
    companion object {
        fun fromJson(offset: JSONObject) = ScrollOffset(offset.getDouble("x"), offset.getDouble("y"), offset.optBoolean("animated"))
    }
}

/** One change to the native tree. */
internal sealed interface RenderMutation {
    class Create(
        val id: Long,
        val kind: String,
        val props: WidgetProps,
    ) : RenderMutation

    class UpdateProps(
        val id: Long,
        val props: WidgetProps,
    ) : RenderMutation

    class UpdateLayout(
        val id: Long,
        val x: Double,
        val y: Double,
        val width: Double,
        val height: Double,
    ) : RenderMutation

    class InsertChild(
        val parent: Long,
        val child: Long,
        val index: Int,
    ) : RenderMutation

    class RemoveChild(
        val parent: Long,
        val child: Long,
    ) : RenderMutation

    class Delete(
        val id: Long,
    ) : RenderMutation
}

/** One committed render: its changes, and the root when it changed. */
internal class RenderBatch(
    val root: Long?,
    val mutations: List<RenderMutation>,
) {
    companion object {
        /** The JSON transaction `lk_app_render` sends. */
        fun fromJson(batch: JSONObject): RenderBatch {
            check(batch.getInt("version") == 1)
            val changes = batch.getJSONArray("mutations")
            val mutations =
                List(changes.length()) { index ->
                    val change = changes.getJSONObject(index)
                    val name = change.keys().next()
                    val item = change.getJSONObject(name)

                    when (name) {
                        "Create" -> {
                            RenderMutation.Create(
                                item.getLong("id"),
                                item.getString("kind"),
                                WidgetProps.fromJson(item.getJSONObject("props")),
                            )
                        }

                        "UpdateProps" -> {
                            RenderMutation.UpdateProps(item.getLong("id"), WidgetProps.fromJson(item.getJSONObject("props")))
                        }

                        "UpdateLayout" -> {
                            RenderMutation.UpdateLayout(
                                item.getLong("id"),
                                item.getDouble("x"),
                                item.getDouble("y"),
                                item.getDouble("width"),
                                item.getDouble("height"),
                            )
                        }

                        "InsertChild" -> {
                            RenderMutation.InsertChild(item.getLong("parent"), item.getLong("child"), item.getInt("index"))
                        }

                        "RemoveChild" -> {
                            RenderMutation.RemoveChild(item.getLong("parent"), item.getLong("child"))
                        }

                        "Delete" -> {
                            RenderMutation.Delete(item.getLong("id"))
                        }

                        else -> {
                            error("Unknown render mutation: $name")
                        }
                    }
                }

            return RenderBatch(if (batch.isNull("root")) null else batch.getLong("root"), mutations)
        }

        /**
         * The binary transaction `lk_app_render_binary` sends, laid out as the
         * Rust bridge's `binary` module documents. Parsing JSON into a tree of
         * objects, then looking each property up by name, was a large part of
         * applying a screen.
         */
        fun fromBinary(bytes: ByteArray): RenderBatch {
            val reader = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
            check(bytes.size >= HEADER && String(bytes, 0, MAGIC.length, Charsets.US_ASCII) == MAGIC) {
                "Malformed render transaction"
            }
            reader.position(MAGIC.length)
            val root = reader.long
            val mutations = List(reader.int) { reader.mutation(bytes) }
            check(!reader.hasRemaining()) { "Malformed render transaction: trailing bytes" }

            return RenderBatch(if (root < 0) null else root, mutations)
        }

        private const val MAGIC = "LKB1"
        private const val HEADER = 16
        private const val U32 = 0xffff_ffffL

        // In wire order: the four first weights, then the ones added after them.
        private val FONT_WEIGHTS =
            arrayOf("regular", "medium", "semibold", "bold", "thin", "extra_light", "light", "extra_bold", "black")
        private val TEXT_ALIGNS = arrayOf("start", "center", "end")
        private val DIRECTIONS = arrayOf("Ltr", "Rtl")

        private fun ByteBuffer.id(): Long = int.toLong() and U32

        private fun ByteBuffer.string(bytes: ByteArray): String {
            val length = int
            check(length in 0..remaining()) { "Malformed render transaction: string length" }
            val text = String(bytes, position(), length, Charsets.UTF_8)
            position(position() + length)

            return text
        }

        private fun ByteBuffer.mutation(bytes: ByteArray): RenderMutation =
            when (val op = get().toInt()) {
                1 -> {
                    val id = id()
                    val length = get().toInt() and 0xff
                    val kind = String(bytes, position(), length, Charsets.UTF_8)
                    position(position() + length)
                    RenderMutation.Create(id, kind, props(bytes))
                }

                2 -> {
                    RenderMutation.UpdateProps(id(), props(bytes))
                }

                3 -> {
                    RenderMutation.UpdateLayout(
                        id(),
                        float.toDouble(),
                        float.toDouble(),
                        float.toDouble(),
                        float.toDouble(),
                    )
                }

                4 -> {
                    RenderMutation.InsertChild(id(), id(), int)
                }

                5 -> {
                    RenderMutation.RemoveChild(id(), id())
                }

                6 -> {
                    RenderMutation.Delete(id())
                }

                else -> {
                    error("Unknown render mutation: $op")
                }
            }

        private fun ByteBuffer.props(bytes: ByteArray): WidgetProps {
            val present = int

            fun has(bit: Int) = present and (1 shl bit) != 0

            fun color(bit: Int) = if (has(bit)) int.toLong() and U32 else null

            val text = if (has(0)) string(bytes) else null
            val source = if (has(1)) string(bytes) else null
            val placeholder = if (has(2)) string(bytes) else null
            val value = if (has(3)) string(bytes) else null
            val accessibilityLabel = if (has(4)) string(bytes) else null
            val color = color(5)
            val background = color(6)
            val borderColor = color(7)
            val enabled = if (has(8)) get().toInt() != 0 else null
            val hidden = if (has(9)) get().toInt() != 0 else null
            val clip = if (has(10)) get().toInt() != 0 else null
            val cornerRadius = if (has(11)) float.toDouble() else null
            val borderWidth = if (has(12)) float.toDouble() else null
            val opacity = if (has(13)) float.toDouble() else null
            val fontSize = if (has(14)) float.toDouble() else null
            val fontWeight = if (has(15)) FONT_WEIGHTS[get().toInt()] else null
            val textAlign = if (has(16)) TEXT_ALIGNS[get().toInt()] else null
            val transform = if (has(17)) transform() else null
            val animation = if (has(18)) animation() else null
            val direction = if (has(19)) DIRECTIONS[get().toInt()] else null
            val italic = if (has(20)) get().toInt() != 0 else null
            val lineHeight =
                if (has(21)) {
                    val tag = get().toInt()
                    val v = float.toDouble()
                    when (tag) {
                        0 -> v * (fontSize ?: 14.0)
                        1 -> v
                        else -> error("Unknown line_height: $tag")
                    }.takeIf { it.isFinite() && it > 0 }
                } else {
                    null
                }
            val fontFamily =
                if (has(22)) {
                    when (val tag = get().toInt()) {
                        0 -> null
                        1 -> int
                        else -> error("Unknown font_family: $tag")
                    }
                } else {
                    null
                }
            val checked = if (has(23)) get().toInt() != 0 else null
            val running = if (has(24)) get().toInt() != 0 else null
            val borderWidths =
                if (has(25)) {
                    BorderWidths(float.toDouble(), float.toDouble(), float.toDouble(), float.toDouble())
                } else {
                    null
                }
            val spans =
                if (has(26)) {
                    val count = short.toInt() and 0xffff
                    require(count * 5 <= remaining()) { "Truncated spans: $count" }
                    List(count) {
                        val spanText = string(bytes)
                        val flags = get().toInt() and 0xff
                        TextSpan(
                            text = spanText,
                            color = if (flags and 1 != 0) int.toLong() and U32 else null,
                            background = if (flags and 2 != 0) int.toLong() and U32 else null,
                            fontWeight = if (flags and 4 != 0) FONT_WEIGHTS[get().toInt()] else null,
                            italic = if (flags and 8 != 0) get().toInt() != 0 else null,
                        )
                    }
                } else {
                    null
                }
            val rest = if (has(31)) JSONObject(string(bytes)) else null

            return WidgetProps(
                text = text,
                source = source,
                placeholder = placeholder,
                value = value,
                accessibilityLabel = accessibilityLabel,
                color = color,
                background = background,
                borderColor = borderColor,
                enabled = enabled,
                hidden = hidden,
                clip = clip,
                cornerRadius = cornerRadius,
                borderWidth = borderWidth,
                opacity = opacity,
                fontSize = fontSize,
                fontWeight = fontWeight,
                textAlign = textAlign,
                transform = transform,
                animation = animation,
                direction = direction ?: rest?.takeUnless { it.isNull("direction") }?.getString("direction"),
                italic = italic ?: (rest?.optBoolean("italic") ?: false),
                lineHeight = lineHeight,
                fontFamily = fontFamily,
                checked = checked ?: rest?.takeUnless { it.isNull("checked") }?.getBoolean("checked"),
                running = running ?: rest?.takeUnless { it.isNull("running") }?.getBoolean("running"),
                borderWidths = borderWidths,
                spans = spans,
                rest = rest,
            )
        }

        private fun ByteBuffer.flag() = get().toInt() != 0

        private fun ByteBuffer.transform() = MotionTransform(MotionOffset(float, float), MotionOffset(float, float), float, float, float)

        private fun ByteBuffer.easing() =
            when (val tag = get().toInt()) {
                0 -> MotionEasing.LINEAR
                1 -> MotionEasing(float, float, float, float)
                else -> error("Unknown easing: $tag")
            }

        private fun ByteBuffer.curve(): MotionCurve =
            when (val tag = get().toInt()) {
                0 -> MotionCurve.Timing(float, easing())
                1 -> MotionCurve.Spring(float, float, float)
                else -> error("Unknown curve: $tag")
            }

        private fun ByteBuffer.visual(): MotionVisual {
            val present = get().toInt()

            return MotionVisual(if (present and 1 != 0) float else null, if (present and 2 != 0) transform() else null)
        }

        private fun ByteBuffer.presence(): MotionPresence {
            val visual = visual()
            val delay = float

            return MotionPresence(visual, curve(), delay)
        }

        private fun ByteBuffer.animation(): MotionAnimation {
            val parts = get().toInt()

            fun has(bit: Int) = parts and (1 shl bit) != 0

            return MotionAnimation(
                transition =
                    if (has(0)) {
                        val properties = get().toInt() and 0xff
                        val delay = float
                        MotionTransition(properties, curve(), delay)
                    } else {
                        null
                    },
                keyframes = if (has(1)) keyframes() else null,
                entering = if (has(2)) presence() else null,
                exiting = if (has(3)) presence() else null,
                layout = if (has(4)) curve() else null,
            )
        }

        private fun ByteBuffer.keyframes(): MotionKeyframes {
            val duration = float
            val delay = float
            val iterations = float
            val alternate = flag()
            val easing = easing()
            val frames =
                List(get().toInt() and 0xff) {
                    MotionKeyframe(float, visual(), if (flag()) easing() else null)
                }

            return MotionKeyframes(frames, duration, delay, iterations, alternate, easing)
        }
    }
}
