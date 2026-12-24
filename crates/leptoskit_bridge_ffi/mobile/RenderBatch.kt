package dev.leptoskit.mobile

import org.json.JSONArray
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
    /** The padding and borders around a label's or a field's text: its frame is the border box. */
    val contentInsets: ContentInsets? = null,
    val spans: List<TextSpan>? = null,
    /** The `id` the app gave the element. */
    val name: String? = null,
    /** Where a scroll view's content is scrolled to. */
    val scrollOffset: ScrollOffset? = null,
    val focused: Boolean? = null,
    /** The serial of a one-shot focus request, as `Element::focus_on` makes it. */
    val focusRequest: Long? = null,
    /** Whether a `Modal` or `Popover` is showing. */
    val overlay: OverlayState? = null,
    val slider: SliderProps? = null,
    val progress: ProgressProps? = null,
    val readOnly: Boolean? = null,
    val maxLength: Int? = null,
    val autocorrect: Boolean? = null,
    /** What a text field holds, as HTML's `autocomplete`. */
    val autocomplete: String? = null,
    val keyboard: String? = null,
    val capitalize: String? = null,
    val submitLabel: String? = null,
    val aria: WidgetAria? = null,
    val rest: JSONObject? = null,
) {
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

    /** Options for a native `Select` widget; it travels in [rest]. */
    val selectOptions: List<SelectOption>? =
        rest?.optJSONArray("select_options")?.let { array ->
            List(array.length()) { index -> SelectOption.fromJson(array.getJSONObject(index)) }
        }

    private val extra: JSONObject? = rest?.optJSONObject("extra")

    /** Whether a `Checkbox` is half ticked, which is shown instead of [checked]: `Element::indeterminate`. */
    val mixed: Boolean = extra?.optJSONObject("indeterminate")?.optBoolean("Bool") == true

    /** The app's words for a mixed state, for the versions of Android that have none. */
    val mixedLabel: String? = extra?.optJSONObject("mixed_label")?.optString("Str")

    /** The app's word for a role that Android has none for. */
    val roleLabel: String? = extra?.optJSONObject("role_label")?.optString("Str")

    /** The language tag of what the element holds: `Element::language`. */
    val language: String? = extra?.optJSONObject("lang")?.optString("Str")

    /** Whether the layout and text writing direction is right-to-left. */
    val isRtl: Boolean get() = direction == "Rtl"

    companion object {
        /** Missing and JSON-null properties are both unset. */
        fun fromJson(props: JSONObject): WidgetProps {
            fun string(key: String) = if (props.isNull(key)) null else props.getString(key)

            fun long(key: String) = if (props.isNull(key)) null else props.getLong(key)

            fun int(key: String) = if (props.isNull(key)) null else props.getInt(key)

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
            val contentInsets = props.optJSONObject("content_insets")?.let(ContentInsets::fromJson)
            val spans = props.optJSONArray("spans")?.let(TextSpan::listFromJson)
            val slider = props.optJSONObject("slider")?.let(SliderProps::fromJson)
            val progress = ProgressProps.fromJson(props)
            val aria = props.optJSONObject("aria")?.let(WidgetAria::fromJson)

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
                contentInsets = contentInsets,
                spans = spans,
                name = string("id"),
                scrollOffset = props.optJSONObject("scroll_offset")?.let(ScrollOffset::fromJson),
                focused = boolean("focused"),
                focusRequest = long("focus_request"),
                overlay = props.optJSONObject("overlay")?.let(OverlayState::fromJson),
                slider = slider,
                progress = progress,
                readOnly = boolean("read_only"),
                maxLength = int("max_length"),
                autocorrect = boolean("autocorrect"),
                autocomplete = string("autocomplete"),
                keyboard = string("keyboard"),
                capitalize = string("capitalize"),
                submitLabel = string("submit_label"),
                aria = aria,
                rest = props,
            )
        }
    }
}

/** Slider range and value, matching `SliderState`. */
internal data class SliderProps(
    val min: Double,
    val max: Double,
    val value: Double,
    val step: Double?,
) {
    companion object {
        fun fromJson(obj: JSONObject) =
            SliderProps(
                min = obj.getDouble("min"),
                max = obj.getDouble("max"),
                value = obj.getDouble("value"),
                step = if (obj.isNull("step")) null else obj.getDouble("step"),
            )
    }
}

/** Progress indicator state, matching `Progress`. */
internal data class ProgressProps(
    val determinate: Double?,
) {
    companion object {
        fun fromJson(props: JSONObject): ProgressProps? =
            when {
                props.isNull("progress") -> {
                    null
                }

                props.optString("progress") == "indeterminate" -> {
                    ProgressProps(null)
                }

                else -> {
                    props.optJSONObject("progress")?.takeIf { it.has("determinate") }?.let {
                        ProgressProps(it.getDouble("determinate"))
                    }
                }
            }
    }
}

/** ARIA accessibility fields carried in typed `LKB1` records or JSON. */
internal data class WidgetAria(
    val role: String? = null,
    val level: Int? = null,
    val hidden: Boolean? = null,
    val live: String? = null,
    val expanded: Boolean? = null,
    val selected: Boolean? = null,
    val checked: String? = null,
    val pressed: String? = null,
    val busy: Boolean? = null,
    val invalid: String? = null,
    val required: Boolean? = null,
    val readOnly: Boolean? = null,
    val modal: Boolean? = null,
    val current: String? = null,
    val posInSet: Int? = null,
    val setSize: Int? = null,
    val description: String? = null,
    val roleDescription: String? = null,
    val valueText: String? = null,
    val tabIndex: Int? = null,
    /** Where a table's rows and cells are, and how many it has, counted from one. */
    val rowCount: Int? = null,
    val rowIndex: Int? = null,
    val columnCount: Int? = null,
    val columnIndex: Int? = null,
) {
    companion object {
        fun fromJson(aria: JSONObject): WidgetAria {
            // Attributes without a property of their own, by their ARIA name.
            val extra = aria.optJSONObject("aria_extra")

            fun string(key: String) = if (aria.isNull(key)) null else aria.getString(key)

            fun int(key: String) = if (aria.isNull(key)) null else aria.getInt(key)

            fun boolean(key: String) = if (aria.isNull(key)) null else aria.getBoolean(key)

            return WidgetAria(
                role = string("role"),
                level = int("aria_level"),
                hidden = boolean("aria_hidden"),
                live = string("aria_live"),
                expanded = boolean("aria_expanded"),
                selected = boolean("aria_selected"),
                checked = string("aria_checked"),
                pressed = string("aria_pressed"),
                busy = boolean("aria_busy"),
                invalid = string("aria_invalid"),
                required = boolean("aria_required"),
                readOnly = boolean("aria_read_only"),
                modal = boolean("aria_modal"),
                current = string("aria_current"),
                posInSet = int("aria_pos_in_set"),
                setSize = int("aria_set_size"),
                description = string("aria_description"),
                roleDescription = string("aria_role_description"),
                valueText = string("aria_value_text"),
                tabIndex = int("tab_index"),
                rowCount = extra?.optString("aria-rowcount")?.toIntOrNull(),
                rowIndex = extra?.optString("aria-rowindex")?.toIntOrNull(),
                columnCount = extra?.optString("aria-colcount")?.toIntOrNull(),
                columnIndex = extra?.optString("aria-colindex")?.toIntOrNull(),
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

/** The space between a text widget's edges and its text, matching `NativeProps::content_insets`. */
internal data class ContentInsets(
    val top: Double,
    val right: Double,
    val bottom: Double,
    val left: Double,
) {
    companion object {
        fun fromJson(obj: JSONObject) =
            ContentInsets(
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

        fun listFromJson(spans: JSONArray) = List(spans.length()) { index -> fromJson(spans.getJSONObject(index)) }
    }
}

/** One selectable option for a native `Select` widget. */
internal data class SelectOption(
    val value: String,
    val label: String,
    val disabled: Boolean = false,
    /** The heading the option is under. */
    val group: String? = null,
) {
    companion object {
        fun fromJson(obj: JSONObject) =
            SelectOption(
                value = obj.getString("value"),
                label = obj.getString("label"),
                disabled = obj.optBoolean("disabled", false),
                group = if (obj.isNull("group")) null else obj.getString("group"),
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
        private val KEYBOARDS =
            arrayOf("text", "email", "number", "decimal", "phone", "url", "search", "date", "time", "date_time")
        private val CAPITALIZES = arrayOf("none", "words", "sentences", "characters")
        private val SUBMIT_LABELS = arrayOf("done", "go", "next", "search", "send")
        private val ARIA_LIVES = arrayOf("off", "polite", "assertive")
        private val ARIA_TRISTATES = arrayOf("false", "true", "mixed")
        private val ARIA_INVALIDS = arrayOf("false", "true", "grammar", "spelling")
        private val ARIA_CURRENTS = arrayOf("false", "true", "page", "step", "location", "date", "time")

        private fun ByteBuffer.id(): Long = int.toLong() and U32

        private fun ByteBuffer.str8(bytes: ByteArray): String {
            val length = get().toInt() and 0xff
            check(length in 0..remaining()) { "Malformed render transaction: str8 length" }
            val text = String(bytes, position(), length, Charsets.UTF_8)
            position(position() + length)

            return text
        }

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
                    val kind = str8(bytes)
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
            val name = if (has(27)) string(bytes) else null
            val scrollOffset =
                if (has(28)) {
                    ScrollOffset(float.toDouble(), float.toDouble(), get().toInt() != 0)
                } else {
                    null
                }
            val focused = if (has(29)) get().toInt() != 0 else null

            var focusRequest: Long? = null
            var overlay: OverlayState? = null
            var slider: SliderProps? = null
            var progress: ProgressProps? = null
            var readOnly: Boolean? = null
            var maxLength: Int? = null
            var autocorrect: Boolean? = null
            var autocomplete: String? = null
            var keyboard: String? = null
            var capitalize: String? = null
            var submitLabel: String? = null
            var aria: WidgetAria? = null
            var contentInsets: ContentInsets? = null

            if (has(30)) {
                val ext = int

                fun hasExt(bit: Int) = ext and (1 shl bit) != 0

                if (hasExt(0)) focusRequest = long
                if (hasExt(1)) overlay = overlay(bytes)
                if (hasExt(2)) slider = slider()
                if (hasExt(3)) progress = progress()
                if (hasExt(4)) readOnly = get().toInt() != 0
                if (hasExt(5)) maxLength = int
                if (hasExt(6)) autocorrect = get().toInt() != 0
                if (hasExt(7)) autocomplete = string(bytes)
                if (hasExt(8)) keyboard = KEYBOARDS[get().toInt()]
                if (hasExt(9)) capitalize = CAPITALIZES[get().toInt()]
                if (hasExt(10)) submitLabel = SUBMIT_LABELS[get().toInt()]
                if (hasExt(11)) aria = aria(bytes)
                if (hasExt(12)) {
                    contentInsets = ContentInsets(float.toDouble(), float.toDouble(), float.toDouble(), float.toDouble())
                }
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
                contentInsets = contentInsets,
                spans = spans ?: rest?.optJSONArray("spans")?.let(TextSpan::listFromJson),
                name = name ?: rest?.takeUnless { it.isNull("id") }?.getString("id"),
                scrollOffset = scrollOffset ?: rest?.optJSONObject("scroll_offset")?.let(ScrollOffset::fromJson),
                focused = focused ?: rest?.takeUnless { it.isNull("focused") }?.getBoolean("focused"),
                focusRequest = focusRequest ?: rest?.takeUnless { it.isNull("focus_request") }?.getLong("focus_request"),
                overlay = overlay ?: rest?.optJSONObject("overlay")?.let(OverlayState::fromJson),
                slider = slider ?: rest?.optJSONObject("slider")?.let(SliderProps::fromJson),
                progress = progress ?: rest?.let(ProgressProps::fromJson),
                readOnly = readOnly ?: rest?.takeUnless { it.isNull("read_only") }?.getBoolean("read_only"),
                maxLength = maxLength ?: rest?.takeUnless { it.isNull("max_length") }?.getInt("max_length"),
                autocorrect = autocorrect ?: rest?.takeUnless { it.isNull("autocorrect") }?.getBoolean("autocorrect"),
                autocomplete = autocomplete ?: rest?.takeUnless { it.isNull("autocomplete") }?.getString("autocomplete"),
                keyboard = keyboard ?: rest?.takeUnless { it.isNull("keyboard") }?.getString("keyboard"),
                capitalize = capitalize ?: rest?.takeUnless { it.isNull("capitalize") }?.getString("capitalize"),
                submitLabel = submitLabel ?: rest?.takeUnless { it.isNull("submit_label") }?.getString("submit_label"),
                aria = aria ?: rest?.optJSONObject("aria")?.let(WidgetAria::fromJson),
                rest = rest,
            )
        }

        private fun ByteBuffer.overlay(bytes: ByteArray): OverlayState {
            val open = get().toInt() != 0
            val flags = get().toInt() and 0xff
            val anchor = if (flags and 1 != 0) string(bytes) else null
            val placement = if (flags and 2 != 0) OverlayPlacement.entries[get().toInt()] else OverlayPlacement.BELOW_START
            val initialFocus = if (flags and 4 != 0) string(bytes) else null

            return OverlayState(open, initialFocus, anchor, placement)
        }

        private fun ByteBuffer.slider(): SliderProps {
            val min = double
            val max = double
            val value = double
            val step = if (get().toInt() != 0) double else null

            return SliderProps(min = min, max = max, value = value, step = step)
        }

        private fun ByteBuffer.progress(): ProgressProps =
            when (val tag = get().toInt()) {
                0 -> ProgressProps(null)
                1 -> ProgressProps(double)
                else -> error("Unknown progress: $tag")
            }

        private fun ByteBuffer.aria(bytes: ByteArray): WidgetAria {
            val mask = int

            fun has(bit: Int) = mask and (1 shl bit) != 0

            val role = if (has(0)) str8(bytes) else null
            val level = if (has(1)) int else null
            val hidden = if (has(2)) get().toInt() != 0 else null
            val live = if (has(3)) ARIA_LIVES[get().toInt()] else null
            // What a live region says. TalkBack reads it from the views, and a new text is no new state.
            if (has(4)) string(bytes)
            val expanded = if (has(5)) get().toInt() != 0 else null
            val selected = if (has(6)) get().toInt() != 0 else null
            val checked = if (has(7)) ARIA_TRISTATES[get().toInt()] else null
            val pressed = if (has(8)) ARIA_TRISTATES[get().toInt()] else null
            val busy = if (has(9)) get().toInt() != 0 else null
            val invalid = if (has(10)) ARIA_INVALIDS[get().toInt()] else null
            val required = if (has(11)) get().toInt() != 0 else null
            val readOnly = if (has(12)) get().toInt() != 0 else null
            val modal = if (has(13)) get().toInt() != 0 else null
            val current = if (has(14)) ARIA_CURRENTS[get().toInt()] else null
            val posInSet = if (has(15)) int else null
            val setSize = if (has(16)) int else null
            val description = if (has(17)) string(bytes) else null
            val roleDescription = if (has(18)) string(bytes) else null
            val valueText = if (has(19)) string(bytes) else null
            val tabIndex = if (has(20)) int else null

            return WidgetAria(
                role = role,
                level = level,
                hidden = hidden,
                live = live,
                expanded = expanded,
                selected = selected,
                checked = checked,
                pressed = pressed,
                busy = busy,
                invalid = invalid,
                required = required,
                readOnly = readOnly,
                modal = modal,
                current = current,
                posInSet = posInSet,
                setSize = setSize,
                description = description,
                roleDescription = roleDescription,
                valueText = valueText,
                tabIndex = tabIndex,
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
