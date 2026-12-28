package dev.leptoskit.mobile

import android.os.Handler
import android.os.Looper
import android.util.AtomicFile
import dev.leptoskit.bridge.NativeBridge
import org.json.JSONObject
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.util.concurrent.Executors

/** Worker-only JNI boundary; no renderer or Android view handle crosses it. */
internal object NativeUpdates {
    @JvmStatic external fun open(
        configuration: ByteArray,
        embedded: ByteArray,
        directory: ByteArray,
    ): Long

    @JvmStatic external fun destroy(handle: Long)

    /** The verified guest inside a store-shipped container. Any thread. */
    @JvmStatic external fun entry(embedded: ByteArray): ByteArray

    @JvmStatic external fun launch(handle: Long): Array<ByteArray>

    @JvmStatic external fun sync(handle: Long): ByteArray

    @JvmStatic external fun observeRollout(
        handle: Long,
        request: ByteArray,
    ): ByteArray

    @JvmStatic external fun snoozeRolloutUntil(
        handle: Long,
        unixSeconds: Long,
    )

    @JvmStatic external fun confirm(
        handle: Long,
        receipt: ByteArray,
    )

    @JvmStatic external fun reject(
        handle: Long,
        receipt: ByteArray,
    )
}

/** STORE_AVAILABLE requires a suitable build confirmed for this installation. */
enum class RolloutConnectivity { OFFLINE, ONLINE, STORE_AVAILABLE }

/** Wait for the begin token before side effects. Complete each token once after settlement. */
sealed interface RolloutWork {
    data object Running : RolloutWork

    data object SafePoint : RolloutWork

    data class Unsaved(
        val sensitive: Boolean,
    ) : RolloutWork

    data class InFlight(
        val sensitive: Boolean,
    ) : RolloutWork

    data class Completed(
        val token: String,
    ) : RolloutWork

    /** Only for a single owner excluding grants throughout save and acknowledgement. */
    data object SavedOrRecovered : RolloutWork

    /** Before an app-wide save. Supersedes the previous receipt without observing policy. */
    data object CaptureRecovery : RolloutWork

    /** After durable reconciliation. Even a completed intervening grant invalidates this receipt. */
    data class AcknowledgeRecovery(
        val receipt: String,
    ) : RolloutWork
}

data class RolloutDecision(
    val action: Action,
    val urgency: Urgency,
    val deadlineUnix: Long?,
    val prompt: Boolean,
) {
    /** ACTIVATE means eligible at the next cold start only. */
    enum class Action { STAGE_SILENTLY, DEFER, WITHDRAW_STAGED, SAVE_OR_RECOVER, ACTIVATE, UPGRADE_VIA_STORE, RECOVERY }

    enum class Urgency { OPTIONAL, GRACE, RESTRICT_NEW_SENSITIVE_OPERATIONS }
}

data class RolloutObservation(
    /** Null before a signed offer arrives. Protected work still needs its token. */
    val decision: RolloutDecision?,
    /** An admission token for a granted begin, or a recovery receipt for CaptureRecovery only. */
    val token: String?,
)

internal fun RolloutWork.request(connectivity: RolloutConnectivity): ByteArray {
    val request = JSONObject().put("connectivity", connectivity.name.lowercase())
    when (this) {
        RolloutWork.Running -> request.put("work", "running")
        RolloutWork.SafePoint -> request.put("work", "safe_point")
        is RolloutWork.Unsaved -> request.put("work", "unsaved").put("sensitive", sensitive)
        is RolloutWork.InFlight -> request.put("work", "in_flight").put("sensitive", sensitive)
        is RolloutWork.Completed -> request.put("work", "completed").put("token", token)
        RolloutWork.SavedOrRecovered -> request.put("work", "saved_or_recovered")
        RolloutWork.CaptureRecovery -> request.put("work", "capture_recovery")
        is RolloutWork.AcknowledgeRecovery -> request.put("work", "acknowledge_recovery").put("token", receipt)
    }

    return request.toString().toByteArray(Charsets.UTF_8)
}

internal fun decodeRollout(bytes: ByteArray): RolloutObservation {
    val report = JSONObject(bytes.toString(Charsets.UTF_8))
    val decision =
        if (report.get("decision") == JSONObject.NULL) {
            null
        } else {
            val value = report.getJSONObject("decision")
            val urgency = RolloutDecision.Urgency.valueOf(value.getString("urgency").uppercase())
            RolloutDecision(
                RolloutDecision.Action.valueOf(value.getString("action").uppercase()),
                urgency,
                if (urgency == RolloutDecision.Urgency.GRACE) value.getLong("deadline_unix") else null,
                value.getBoolean("prompt"),
            )
        }

    return RolloutObservation(decision, if (report.has("token")) report.getString("token") else null)
}

/** Owned launch bytes and the opaque receipt identifying exactly this launch. */
internal data class NativeLaunch(
    val wasm: ByteArray,
    val receipt: ByteArray,
    val version: String,
    val build: Long,
    val candidate: Boolean,
)

internal data class NativeSync(
    val staged: Boolean,
    val version: String,
    val build: Long,
    val contract: NativeContract?,
) {
    val message: String
        get() {
            val release = if (staged) "Update $version ($build) downloaded" else "Up to date"
            val evidence =
                when (contract) {
                    NativeContract.VERIFIED -> "Host requirements checked."
                    NativeContract.INCOMPLETE -> "Plugin availability not fully checked."
                    NativeContract.LEGACY -> "Legacy compatibility checks only."
                    null -> "Compatibility not reported."
                }

            return "$release. $evidence"
        }
}

internal enum class NativeContract {
    VERIFIED,
    INCOMPLETE,
    LEGACY,
    ;

    companion object {
        fun parse(metadata: JSONObject): NativeContract? {
            if (!metadata.has("contract") || metadata.isNull("contract")) return null

            return when (val value = metadata.getString("contract")) {
                "verified" -> VERIFIED
                "incomplete" -> INCOMPLETE
                "legacy" -> LEGACY
                else -> error("Invalid compatibility state: $value")
            }
        }
    }
}

/**
 * Owns the update manager on one process-wide worker. Close is queued after any
 * bounded download, before a recreated Activity can open the same private store.
 * The directory lease also rejects accidentally overlapping live application views.
 */
internal class NativeReleases(
    private val directory: File,
    private val embedded: ByteArray,
    private val configuration: ByteArray,
) : NativeReleaseStore {
    private companion object {
        val worker = Executors.newSingleThreadExecutor { task -> Thread(task, "leptoskit-updates") }
        val directories = mutableSetOf<String>()
    }

    private val main = Handler(Looper.getMainLooper())
    private val dismissal = AtomicFile(File(directory, "dismissed-notice"))
    private var handle = 0L

    @Volatile private var closed = false

    fun open(completion: (Result<Unit>) -> Unit) =
        submit(completion) {
            NativeBridge.load()
            val path = directory.absolutePath
            check(directories.add(path)) { "An application already owns this update store" }
            try {
                handle = NativeUpdates.open(configuration, embedded, path.toByteArray(Charsets.UTF_8))
                check(handle != 0L) { "Cannot open update store" }
            } catch (error: Exception) {
                directories.remove(path)
                throw error
            }
        }

    override fun launch(completion: (Result<NativeLaunch>) -> Unit) =
        submit(completion) {
            val values = NativeUpdates.launch(requireHandle())
            check(values.size == 2) { "Invalid native launch response" }
            val metadata = JSONObject(values[1].toString(Charsets.UTF_8))
            NativeLaunch(
                values[0],
                metadata.getString("receipt").toByteArray(Charsets.UTF_8),
                metadata.getString("version"),
                metadata.getLong("build"),
                metadata.getBoolean("candidate"),
            )
        }

    override fun sync(completion: (Result<NativeSync>) -> Unit) =
        submit(completion) {
            val metadata = JSONObject(NativeUpdates.sync(requireHandle()).toString(Charsets.UTF_8))
            val status = metadata.getString("status")
            check(status == "staged" || status == "current") { "Invalid update status: $status" }
            NativeSync(
                status == "staged",
                metadata.getString("version"),
                metadata.getLong("build"),
                NativeContract.parse(metadata),
            )
        }

    override fun observeRollout(
        work: RolloutWork,
        connectivity: RolloutConnectivity,
        completion: (Result<RolloutObservation>) -> Unit,
    ) = submit(completion) { decodeRollout(NativeUpdates.observeRollout(requireHandle(), work.request(connectivity))) }

    override fun eligibleNotice(completion: (Result<String?>) -> Unit) =
        submit(completion) {
            val request = """{"work":"notice","connectivity":"offline"}""".toByteArray()
            val response = JSONObject(NativeUpdates.observeRollout(requireHandle(), request).toString(Charsets.UTF_8))

            val bundle = response.get("eligible") as? String ?: return@submit null
            val dismissed =
                try {
                    dismissal.openRead().bufferedReader().use { it.readLine() }
                } catch (_: FileNotFoundException) {
                    null
                }

            bundle.takeUnless { it == dismissed }
        }

    override fun dismissNotice(bundle: String) {
        // Queue before close, even if the last view is destroyed immediately.
        worker.execute {
            try {
                val stream = dismissal.startWrite()
                try {
                    stream.write(bundle.toByteArray())
                    dismissal.finishWrite(stream)
                } catch (error: IOException) {
                    dismissal.failWrite(stream)
                    throw error
                }
            } catch (error: IOException) {
                NativeLog.warn(NativeLog.BRIDGE, "cannot remember update dismissal", error)
            }
        }
    }

    override fun snoozeRollout(
        unixSeconds: Long,
        completion: (Result<Unit>) -> Unit,
    ) = submit(completion) { NativeUpdates.snoozeRolloutUntil(requireHandle(), unixSeconds) }

    override fun confirm(
        launch: NativeLaunch,
        completion: (Result<Unit>) -> Unit,
    ) = submit(completion) { NativeUpdates.confirm(requireHandle(), launch.receipt) }

    override fun reject(
        launch: NativeLaunch,
        completion: (Result<Unit>) -> Unit,
    ) = submit(completion) { NativeUpdates.reject(requireHandle(), launch.receipt) }

    private fun requireHandle(): Long {
        check(handle != 0L) { "Update store is not open" }

        return handle
    }

    private fun <T> submit(
        completion: (Result<T>) -> Unit,
        operation: () -> T,
    ) {
        check(!closed) { "Update store is closed" }
        worker.execute {
            if (closed) return@execute
            val result = execute(operation)

            main.post { if (!closed) completion(result) }
        }
    }

    private fun <T> execute(operation: () -> T): Result<T> =
        try {
            Result.success(operation())
        } catch (error: Exception) {
            Result.failure(error)
        }

    override fun close() {
        if (closed) return
        closed = true
        worker.execute {
            if (handle != 0L) {
                NativeUpdates.destroy(handle)
                handle = 0L
                directories.remove(directory.absolutePath)
            }
        }
    }
}
