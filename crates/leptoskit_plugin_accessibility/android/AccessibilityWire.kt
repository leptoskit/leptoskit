package dev.leptoskit.plugins.accessibility

import dev.leptoskit.bridge.PluginException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.CharacterCodingException

/** Five flags and the text scale, each a little-endian u32. */
internal const val SETTINGS_BYTES = 24
private const val FLAGS = 5

/** The urgency and the text's length come before an announcement's text. */
private const val HEADER_BYTES = 8
private const val LONGEST_ANNOUNCEMENT = 4096
private const val ASSERTIVE = 1

private const val UNKNOWN = 0
private const val NO = 1
private const val YES = 2

/** What the person asked their device for; null is what Android doesn't say. */
internal data class AccessibilitySettings(
    val screenReader: Boolean? = null,
    val reduceMotion: Boolean? = null,
    val boldText: Boolean? = null,
    val increaseContrast: Boolean? = null,
    val reduceTransparency: Boolean? = null,
    val textScale: Float? = null,
) {
    fun encode(): ByteArray {
        val output = ByteBuffer.allocate(SETTINGS_BYTES).order(ByteOrder.LITTLE_ENDIAN)

        for (flag in listOf(screenReader, reduceMotion, boldText, increaseContrast, reduceTransparency)) {
            output.putInt(
                when (flag) {
                    null -> UNKNOWN
                    false -> NO
                    true -> YES
                },
            )
        }

        return output.putFloat(textScale ?: 0f).array()
    }
}

/** Echoes the caller's last settings back, refusing what the Rust decoder would refuse. */
internal fun validateSettings(payload: ByteBuffer): ByteArray {
    if (payload.remaining() != SETTINGS_BYTES) throw PluginException(PluginException.INVALID_ARGUMENT)

    val bytes = ByteArray(SETTINGS_BYTES).also { payload.get(it) }
    val fields = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
    val flags = (0 until FLAGS).all { fields.int in UNKNOWN..YES }
    val scale = fields.int
    val size = Float.fromBits(scale)

    if (!flags || (scale != 0 && !(size.isFinite() && size > 0f))) {
        throw PluginException(PluginException.INVALID_ARGUMENT)
    }

    return bytes
}

/** Something for a screen reader to say, and whether it may interrupt. */
internal data class Announcement(
    val text: String,
    val assertive: Boolean,
)

internal fun decodeAnnouncement(payload: ByteBuffer): Announcement {
    if (payload.remaining() < HEADER_BYTES) throw PluginException(PluginException.INVALID_ARGUMENT)

    val fields = payload.slice().order(ByteOrder.LITTLE_ENDIAN)
    val urgency = fields.int
    val length = Integer.toUnsignedLong(fields.int)

    if (length > LONGEST_ANNOUNCEMENT) throw PluginException(PluginException.TOO_LARGE)

    if (urgency !in 0..ASSERTIVE || length != fields.remaining().toLong()) {
        throw PluginException(PluginException.INVALID_ARGUMENT)
    }

    val text =
        try {
            Charsets.UTF_8
                .newDecoder()
                .decode(fields)
                .toString()
        } catch (_: CharacterCodingException) {
            throw PluginException(PluginException.INVALID_ARGUMENT)
        }

    if (text.isBlank()) throw PluginException(PluginException.INVALID_ARGUMENT)

    return Announcement(text, urgency == ASSERTIVE)
}
