package dev.solanakit.wallet

import android.content.Context
import dev.leptoskit.bridge.NativePlugin
import dev.leptoskit.bridge.PluginException
import dev.leptoskit.bridge.utf8
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** LeptosKit byte protocol for the Solana Kit Android wallet platform. */
class MwaPlatform(
    context: Context,
) : NativePlugin {
    override val name = "solana-wallet-platform"
    override val methods: IntArray
        get() = intArrayOf(AVAILABLE, LAUNCH, ENTROPY)

    private val platform = AndroidWalletPlatform(context)
    private var closed = false

    override suspend fun invoke(
        method: Int,
        payload: ByteBuffer,
    ): ByteArray {
        if (closed) throw PluginException(PluginException.UNAVAILABLE)

        try {
            return when (method) {
                AVAILABLE -> {
                    requirePayload(!payload.hasRemaining())

                    byteArrayOf(if (platform.available()) 1 else 0)
                }

                LAUNCH -> {
                    requirePayload(payload.remaining() in 1..MAX_URI_BYTES)
                    platform.launch(payload.utf8())
                    byteArrayOf()
                }

                ENTROPY -> {
                    requirePayload(payload.remaining() == Int.SIZE_BYTES)
                    platform.entropy(payload.asReadOnlyBuffer().order(ByteOrder.BIG_ENDIAN).int)
                }

                else -> {
                    throw PluginException(PluginException.UNAVAILABLE)
                }
            }
        } catch (error: WalletPlatformException) {
            val code =
                when (error.reason) {
                    WalletPlatformError.INVALID_ARGUMENT -> PluginException.INVALID_ARGUMENT
                    WalletPlatformError.UNAVAILABLE -> PluginException.UNAVAILABLE
                    WalletPlatformError.PERMISSION_DENIED -> PluginException.PERMISSION_DENIED
                    WalletPlatformError.NATIVE -> PluginException.NATIVE
                }
            throw PluginException(code, error.cause)
        }
    }

    override fun close() {
        closed = true
        platform.close()
    }

    companion object {
        const val AVAILABLE = 0
        const val LAUNCH = 1
        const val ENTROPY = 2
        const val MAX_ENTROPY_BYTES = 4096
        private const val MAX_URI_BYTES = 4096
    }
}

private fun requirePayload(valid: Boolean) {
    if (!valid) throw PluginException(PluginException.INVALID_ARGUMENT)
}
