package dev.leptoskit.plugins.homewidgets

import dev.leptoskit.bridge.PluginException
import java.nio.ByteBuffer

/**
 * Everything one widget shows, decoded from what the app published. The Rust
 * side is `leptoskit_plugin_home_widgets::layout::Widget`.
 */
internal class WidgetContent(
    val kind: String,
    val link: String,
    val background: WidgetPaint?,
    private val pictures: List<WidgetPicture>,
) {
    /** What shows at [now], in milliseconds since 1970. */
    fun pictureAt(now: Long): WidgetPicture = pictures.last { it.from <= now }

    /** When it next changes by itself, if it does. */
    fun changeAfter(now: Long): Long? = pictures.firstOrNull { it.from > now }?.from

    companion object {
        const val MAXIMUM_BYTES = 64 * 1024

        fun decode(payload: ByteBuffer): WidgetContent {
            if (payload.remaining() > MAXIMUM_BYTES) throw PluginException(PluginException.TOO_LARGE)
            val reader = Reader(payload, MAXIMUM_BYTES)
            valid(reader.u32() == 1)
            val kind = reader.identifier()
            val link = reader.link()
            val background = reader.paint()
            val pictures = List(reader.count(1, 9)) { reader.picture() }
            valid(pictures[0].from == 0L)
            valid(pictures.zipWithNext().all { (earlier, later) -> earlier.from < later.from })
            reader.finish()

            return WidgetContent(kind, link, background, pictures)
        }
    }
}

/** One picture of a widget: a layout for each size the app described. */
internal class WidgetPicture(
    /** Milliseconds since 1970. */
    val from: Long,
    private val layouts: Map<Int, WidgetNode>,
) {
    /** The layout at [size], or the next smaller one there is. */
    fun layoutAt(size: Int): WidgetNode? = (size downTo SMALL).firstNotNullOfOrNull(layouts::get)

    fun sizes(): List<Int> = layouts.keys.filter { it <= EXTRA_LARGE }.sorted()

    companion object {
        const val SMALL = 0
        const val MEDIUM = 1
        const val LARGE = 2
        const val EXTRA_LARGE = 3
    }
}

/** A colour for light surfaces and one for dark ones, as `0xAARRGGBB`. */
internal class WidgetPaint(
    val light: Int,
    val dark: Int,
)

internal enum class WidgetTextStyle(
    val sp: Float,
    val emphasised: Boolean,
) {
    BODY(14f, false),
    HEADLINE(16f, true),
    DISPLAY(26f, true),
    CAPTION(12f, false),
    LABEL(13f, true),
}

internal sealed interface WidgetNode {
    /** Whether it shares what its parent has left along the parent's axis. */
    val fill: Boolean

    /** Whether it needs all the width, or height, it can be given. */
    val stretchesWidth: Boolean get() = false
    val stretchesHeight: Boolean get() = false

    class Stack(
        override val fill: Boolean,
        val row: Boolean,
        val gap: Int,
        /** 0 at the start, 1 in the middle, 2 at the end. */
        val align: Int,
        val children: List<WidgetNode>,
    ) : WidgetNode {
        // A button that fills takes a column's width, and never its height.
        override val stretchesWidth =
            children.any { (it.fill && (row || it is Button)) || it.stretchesWidth }
        override val stretchesHeight =
            children.any { (it.fill && !row && it !is Button) || it.stretchesHeight }
    }

    class Text(
        override val fill: Boolean,
        val value: String,
        val style: WidgetTextStyle,
        val paint: WidgetPaint?,
        val lines: Int,
    ) : WidgetNode

    class Symbol(
        override val fill: Boolean,
        val icon: String,
        val style: WidgetTextStyle,
        val paint: WidgetPaint?,
    ) : WidgetNode

    class Progress(
        override val fill: Boolean,
        val permille: Int,
        val paint: WidgetPaint?,
    ) : WidgetNode {
        override val stretchesWidth = true
    }

    class Button(
        override val fill: Boolean,
        val id: String,
        val label: String,
        val spoken: String,
        val icon: String?,
        /** Whether a press opens the app, at [link] when there is one. */
        val opens: Boolean,
        val link: String,
        val ink: WidgetPaint?,
        val surface: WidgetPaint?,
        val edge: WidgetPaint?,
    ) : WidgetNode

    data object Spacer : WidgetNode {
        override val fill = true
    }
}

/** Drawable suffixes, in `layout::Icon`'s order. */
private val ICONS =
    listOf(
        "dot",
        "play",
        "pause",
        "stop",
        "save",
        "clock",
        "microphone",
        "waveform",
        "warning",
        "check",
        "upload",
        "location",
        "forward",
        "lock",
        "refresh",
    )

private const val MAXIMUM_NODES = 64
private const val MAXIMUM_DEPTH = 8

private fun valid(condition: Boolean) {
    if (!condition) throw PluginException(PluginException.INVALID_ARGUMENT)
}

private fun Reader.count(
    minimum: Int,
    maximum: Int,
): Int {
    val value = u32()
    valid(value >= minimum)

    if (value > maximum) throw PluginException(PluginException.TOO_LARGE)

    return value
}

private fun Reader.flag(): Boolean {
    val value = u32()
    valid(value == 0 || value == 1)

    return value == 1
}

private fun <T> Reader.choice(choices: List<T>): T {
    val value = u32()
    valid(value in choices.indices)

    return choices[value]
}

private fun Reader.link(): String {
    val link = text(2048, multiline = false, required = false)
    valid(link.isEmpty() || isAllowedUrl(link))

    return link
}

private fun Reader.paint(): WidgetPaint? = if (flag()) WidgetPaint(u32(), u32()) else null

private fun Reader.picture(): WidgetPicture {
    val seconds = (u32().toLong() and 0xFFFF_FFFFL) or (u32().toLong() shl 32)
    // Far enough for any date, and still a date once in milliseconds.
    valid(seconds in 0..Long.MAX_VALUE / 1000)
    val layouts = mutableMapOf<Int, WidgetNode>()

    repeat(count(1, 7)) {
        val size = u32()
        valid(size in 0..6 && size !in layouts)
        val nodes = intArrayOf(0)
        layouts[size] = node(1, nodes)
    }

    return WidgetPicture(seconds * 1000, layouts)
}

private fun Reader.node(
    depth: Int,
    nodes: IntArray,
): WidgetNode {
    nodes[0] += 1

    if (nodes[0] > MAXIMUM_NODES || depth > MAXIMUM_DEPTH) {
        throw PluginException(PluginException.TOO_LARGE)
    }

    val tag = u32()
    val fill = flag()

    return when (tag) {
        0, 1 -> {
            val gap = count(0, 32)
            val align = choice(listOf(0, 1, 2))
            val children = List(count(0, MAXIMUM_NODES)) { node(depth + 1, nodes) }
            WidgetNode.Stack(fill, tag == 1, gap, align, children)
        }

        2 -> {
            val value = text(256, multiline = false, required = false)
            val style = choice(WidgetTextStyle.entries)
            val paint = paint()
            val lines = u32()
            valid(lines in 1..6)
            // Android has no counterpart to hiding text on a locked screen.
            flag()
            WidgetNode.Text(fill, value, style, paint, lines)
        }

        3 -> {
            WidgetNode.Symbol(fill, choice(ICONS), choice(WidgetTextStyle.entries), paint())
        }

        4 -> {
            val permille = u32()
            valid(permille in 0..1000)
            WidgetNode.Progress(fill, permille, paint())
        }

        5 -> {
            val button =
                WidgetNode.Button(
                    fill,
                    id = identifier(),
                    label = text(256, multiline = false, required = true),
                    spoken = text(256, multiline = false, required = false),
                    icon = choice(listOf(null) + ICONS),
                    opens = flag(),
                    link = link(),
                    ink = paint(),
                    surface = paint(),
                    edge = paint(),
                )
            valid(button.opens || button.link.isEmpty())
            button
        }

        6 -> {
            valid(fill)
            WidgetNode.Spacer
        }

        else -> {
            throw PluginException(PluginException.INVALID_ARGUMENT)
        }
    }
}
