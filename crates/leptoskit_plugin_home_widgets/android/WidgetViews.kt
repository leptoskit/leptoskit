package dev.leptoskit.plugins.homewidgets

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.text.SpannableString
import android.text.Spanned
import android.text.style.TypefaceSpan
import android.util.SizeF
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.widget.RemoteViews

/**
 * Turns a widget's layout into the views a launcher draws. A launcher inflates
 * them in its own process from this app's resources, and lets only a few
 * properties change afterwards. So the build generates each view once for
 * every way it can be sized (`lk_widget_text_fw` fills its row and wraps its
 * height), and this picks between them.
 */
internal class WidgetViews(
    private val context: Context,
    private val provider: ComponentName,
    private val content: WidgetContent,
) {
    private val resources = context.resources
    private val density = resources.displayMetrics.density
    private val night =
        resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK ==
            Configuration.UI_MODE_NIGHT_YES

    /** Views for a widget of any size, or for the size in [options] before Android 12. */
    fun picture(
        picture: WidgetPicture,
        options: Bundle,
    ): RemoteViews {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val sizes = picture.sizes().associate { SIZES[it] to root(picture.layoutAt(it)!!) }

            if (sizes.isNotEmpty()) return RemoteViews(sizes)
        }

        val width = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, 0)
        val height = options.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, 0)
        val sizes = picture.sizes()
        val size =
            sizes.lastOrNull { SIZES[it].width <= width && SIZES[it].height <= height }
                ?: sizes.firstOrNull()

        return size?.let { root(picture.layoutAt(it)!!) } ?: empty(context, content.kind)
    }

    internal fun root(node: WidgetNode): RemoteViews {
        val views = views("root")
        content.background?.let { views.tint("background", it) }
        views.addView(id("content"), node(node, "mm"))
        views.setOnClickPendingIntent(android.R.id.background, open(content.link))

        return views
    }

    private fun node(
        node: WidgetNode,
        size: String,
    ): RemoteViews =
        when (node) {
            is WidgetNode.Stack -> stack(node, size)
            is WidgetNode.Text -> text(node, size)
            is WidgetNode.Symbol -> symbol(node)
            is WidgetNode.Progress -> progress(node, size)
            is WidgetNode.Button -> button(node, size)
            is WidgetNode.Spacer -> views("column_$size")
        }

    private fun stack(
        stack: WidgetNode.Stack,
        size: String,
    ): RemoteViews {
        val views = views(if (stack.row) "row_$size" else "column_$size")
        val view = id("stack")
        views.setInt(
            view,
            "setGravity",
            if (stack.row) {
                Gravity.START or listOf(Gravity.TOP, Gravity.CENTER_VERTICAL, Gravity.BOTTOM)[stack.align]
            } else {
                Gravity.TOP or listOf(Gravity.START, Gravity.CENTER_HORIZONTAL, Gravity.END)[stack.align]
            },
        )

        stack.children.forEachIndexed { index, child ->

            if (index > 0 && stack.gap > 0) views.addView(view, gap(stack))
            views.addView(view, node(child, size(child, stack.row)))
        }

        return views
    }

    /** The width and height of [child] in a row or a column: `w`rap, `m`atch, or `f`ill. */
    private fun size(
        child: WidgetNode,
        row: Boolean,
    ): String {
        val width = if (child.stretchesWidth) "m" else "w"
        val height = if (child.stretchesHeight) "m" else "w"

        return when {
            // Matching the width inside a row would push out what comes after.
            row -> (if (child.fill || child.stretchesWidth) "f" else "w") + height

            // In a column a button takes the width, and keeps its height.
            child.fill && child is WidgetNode.Button -> "mw"

            child.fill -> "mf"

            child.stretchesHeight -> width + "f"

            else -> width + height
        }
    }

    /** Padding is the one spacing every Android version lets a widget set. */
    private fun gap(stack: WidgetNode.Stack): RemoteViews {
        val pixels = (stack.gap * density).toInt()
        val views = views("gap")
        views.setViewPadding(
            id("gap"),
            if (stack.row) pixels else 0,
            if (stack.row) 0 else pixels,
            0,
            0,
        )

        return views
    }

    private fun text(
        text: WidgetNode.Text,
        size: String,
    ): RemoteViews {
        val views = views("text_$size")
        val view = id("text")
        views.setTextViewText(view, styled(text.value, text.style))
        views.setTextViewTextSize(view, TypedValue.COMPLEX_UNIT_SP, text.style.sp)
        views.setInt(view, "setMaxLines", text.lines)
        views.color(view, "setTextColor", text.paint ?: ink(text.style))

        return views
    }

    private fun symbol(symbol: WidgetNode.Symbol): RemoteViews {
        val views = views("symbol")
        views.icon("symbol", symbol.icon, symbol.style, symbol.paint ?: ink(symbol.style))

        return views
    }

    private fun progress(
        progress: WidgetNode.Progress,
        size: String,
    ): RemoteViews {
        val views = views("progress_$size")
        views.setProgressBar(id("progress"), 1000, progress.permille, false)

        if (progress.paint != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            views.setColorStateList(
                id("progress"),
                "setProgressTintList",
                ColorStateList.valueOf(progress.paint.light),
                ColorStateList.valueOf(progress.paint.dark),
            )
        }

        return views
    }

    private fun button(
        button: WidgetNode.Button,
        size: String,
    ): RemoteViews {
        val views = views("button_$size")
        val ink = button.ink ?: INK
        views.setTextViewText(id("label"), styled(button.label, WidgetTextStyle.LABEL))
        views.color(id("label"), "setTextColor", ink)
        button.icon?.let {
            views.setViewVisibility(id("icon"), View.VISIBLE)
            views.icon("icon", it, WidgetTextStyle.HEADLINE, ink)
        }
        views.tint("surface", button.surface ?: SURFACE)
        button.edge?.let {
            views.setViewVisibility(id("edge"), View.VISIBLE)
            views.tint("edge", it)
        }
        views.setContentDescription(id("button"), button.spoken.ifEmpty { button.label })
        views.setOnClickPendingIntent(
            id("button"),
            if (button.opens) open(button.link) else press(button.id),
        )

        return views
    }

    private fun press(button: String): PendingIntent =
        PendingIntent.getBroadcast(
            context,
            0,
            Intent(LeptosKitWidgetProvider.ACTION_PRESS)
                .setComponent(provider)
                // Extras don't tell two pending intents apart; this does.
                .setData(Uri.fromParts("leptoskit-widget", button, null)),
            PendingIntent.FLAG_IMMUTABLE,
        )

    private fun open(link: String): PendingIntent? {
        val intent =
            if (link.isEmpty()) {
                context.packageManager.getLaunchIntentForPackage(context.packageName)
            } else {
                Intent(Intent.ACTION_VIEW, Uri.parse(link)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }

        // An app's own link stays in the app even when another one claims it.
        if (link.isNotEmpty() && !link.startsWith("http")) intent?.setPackage(context.packageName)

        return intent?.let {
            PendingIntent.getActivity(context, 0, it, PendingIntent.FLAG_IMMUTABLE)
        }
    }

    private fun styled(
        text: String,
        style: WidgetTextStyle,
    ): CharSequence {
        if (!style.emphasised) return text
        return SpannableString(text).apply {
            setSpan(TypefaceSpan("sans-serif-medium"), 0, length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
    }

    private fun RemoteViews.icon(
        view: String,
        icon: String,
        style: WidgetTextStyle,
        paint: WidgetPaint,
    ) {
        val pixels =
            TypedValue
                .applyDimension(
                    TypedValue.COMPLEX_UNIT_SP,
                    style.sp * 1.2f,
                    resources.displayMetrics,
                ).toInt()
        setInt(id(view), "setMaxWidth", pixels)
        setInt(id(view), "setMaxHeight", pixels)
        setImageViewResource(id(view), resource(context, "drawable", "icon_$icon"))
        tint(view, paint)
    }

    private fun RemoteViews.tint(
        view: String,
        paint: WidgetPaint,
    ) = color(id(view), "setColorFilter", paint)

    /** Follows the launcher's light or dark mode on Android 12 and later. */
    private fun RemoteViews.color(
        view: Int,
        method: String,
        paint: WidgetPaint,
    ) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            setColorInt(view, method, paint.light, paint.dark)
        } else {
            setInt(view, method, if (night) paint.dark else paint.light)
        }
    }

    private fun ink(style: WidgetTextStyle) = if (style == WidgetTextStyle.CAPTION) QUIET_INK else INK

    private fun views(layout: String) = RemoteViews(context.packageName, resource(context, "layout", layout))

    private fun id(name: String) = resource(context, "id", name)

    companion object {
        private val INK = WidgetPaint(Color.rgb(0x1B, 0x1B, 0x1F), Color.rgb(0xF2, 0xF0, 0xF4))
        private val QUIET_INK = WidgetPaint(Color.rgb(0x5B, 0x5A, 0x62), Color.rgb(0xC7, 0xC5, 0xD0))
        private val SURFACE = WidgetPaint(Color.rgb(0xE6, 0xE5, 0xEC), Color.rgb(0x3A, 0x39, 0x41))

        /** The least room each size is drawn in, in `dp`, by `layout::Size`. */
        private val SIZES = listOf(SizeF(40f, 40f), SizeF(210f, 40f), SizeF(210f, 200f), SizeF(420f, 200f))

        /** The widget's name, before the app has published anything to show. */
        fun empty(
            context: Context,
            kind: String,
        ) = RemoteViews(
            context.packageName,
            resource(context, "layout", "empty_" + kind.replace('-', '_')),
        )

        /** Generated resources are found by name: the app's `R` class isn't known here. */
        private fun resource(
            context: Context,
            type: String,
            name: String,
        ): Int = context.resources.getIdentifier("lk_widget_$name", type, context.packageName)
    }
}
