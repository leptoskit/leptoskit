package dev.leptoskit.mobile

import android.content.Context
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.os.Build
import dev.leptoskit.bridge.NativePlugin
import dev.leptoskit.bridge.PluginException
import dev.leptoskit.bridge.utf8
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.suspendCancellableCoroutine
import org.json.JSONException
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.coroutines.coroutineContext

/** Main-thread callbacks. Never gate reading, saving, settlement or recovery. A store action requires a user tap. */
interface RolloutUpdates {
    fun observeRollout(
        work: RolloutWork,
        connectivity: RolloutConnectivity,
        completion: (Result<RolloutObservation>) -> Unit,
    )

    fun snoozeRollout(
        unixSeconds: Long,
        completion: (Result<Unit>) -> Unit,
    )
}

/** A failed identity check must not grant the guest's explicit disabled bypass. */
internal object UnavailableRollout : RolloutUpdates {
    override fun observeRollout(
        work: RolloutWork,
        connectivity: RolloutConnectivity,
        completion: (Result<RolloutObservation>) -> Unit,
    ) = completion(Result.failure(PluginException(PluginException.UNAVAILABLE)))

    override fun snoozeRollout(
        unixSeconds: Long,
        completion: (Result<Unit>) -> Unit,
    ) = completion(Result.failure(PluginException(PluginException.UNAVAILABLE)))
}

@Suppress("DEPRECATION")
private fun Context.installedPackageInfo(): PackageInfo? =
    try {
        packageManager.getPackageInfo(packageName, 0)
    } catch (_: PackageManager.NameNotFoundException) {
        null
    } catch (error: RuntimeException) {
        // The package service can be unavailable even for our own APK.
        NativeLog.warn(NativeLog.BRIDGE, "Cannot read installed package", error)
        null
    }

internal data class InstalledPackage(
    val id: String,
    val version: String,
    val build: Long,
) {
    companion object {
        @Suppress("DEPRECATION")
        fun read(context: Context): InstalledPackage? {
            val info = context.installedPackageInfo() ?: return null
            val build = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) info.longVersionCode else info.versionCode.toLong()

            return InstalledPackage(info.packageName, info.versionName ?: return null, build)
        }
    }
}

private fun parseSettings(configuration: ByteArray): JSONObject? =
    try {
        JSONObject(configuration.toString(Charsets.UTF_8))
    } catch (_: JSONException) {
        null
    }

// Android's optLong also accepts numeric strings and truncates fractional builds.
private fun JSONObject.nativeBuild(): Long? {
    val value = opt("native_build")

    if (value !is Int && value !is Long) return null

    return value.toLong()
}

private fun InstalledPackage.matches(track: JSONObject): Boolean {
    if (id.isBlank() || track.opt("package_id") != id) return false

    if (version.isBlank() || track.opt("native_version") != version) return false

    return build > 0 && track.nativeBuild() == build
}

/** Check the installed APK before opening a store or reusing another Activity's session. */
internal enum class NativeUpdateMode {
    DISABLED,
    LEGACY,
    QUIET,
    BLOCKED,
    ;

    fun session(open: () -> NativeReleaseStore): NativeQuietUpdates? {
        if (this != QUIET) return null

        return NativeQuietUpdates.shared(open)
    }

    companion object {
        fun resolve(
            configuration: ByteArray,
            development: Boolean,
            installed: () -> InstalledPackage?,
        ): NativeUpdateMode {
            val settings = parseSettings(configuration) ?: return BLOCKED
            val enabled = settings.opt("enabled") as? Boolean ?: return BLOCKED

            if (!enabled) return DISABLED

            val track = settings.optJSONObject("track") ?: return legacyMode(settings, development)

            val apk = installed() ?: return BLOCKED

            return if (settings.targetsAndroid() && apk.matches(track)) QUIET else BLOCKED
        }

        private fun JSONObject.targetsAndroid(): Boolean {
            val host = optJSONObject("runtime")?.optJSONObject("host")

            return host?.opt("platform") == "android"
        }

        private fun legacyMode(
            settings: JSONObject,
            development: Boolean,
        ): NativeUpdateMode {
            if (!settings.isNull("track") && settings.opt("track") !is String) return BLOCKED

            val channel = settings.opt("channel") as? String

            if (channel?.startsWith("native-v1-") == true) return BLOCKED

            return if (development) DISABLED else LEGACY
        }
    }
}

/** The update-store calls the quiet session makes; completions arrive on the main thread. */
internal interface NativeReleaseStore :
    AutoCloseable,
    RolloutUpdates {
    fun launch(completion: (Result<NativeLaunch>) -> Unit)

    fun confirm(
        launch: NativeLaunch,
        completion: (Result<Unit>) -> Unit,
    )

    fun reject(
        launch: NativeLaunch,
        completion: (Result<Unit>) -> Unit,
    )

    fun sync(completion: (Result<NativeSync>) -> Unit)

    fun eligibleNotice(completion: (Result<String?>) -> Unit)

    fun dismissNotice(bundle: String)
}

/**
 * Quiet code push for one process. A store build opts in by shipping
 * `codepush.json` with `enabled: true` and a `track` matching the installed
 * APK. Legacy configurations keep the application view's own update bar.
 *
 * The first Activity selects the release this process runs. Every Activity
 * recreated later in the same process, after rotation, a theme change or a
 * return from the background, runs those same bytes under the same receipt:
 * launching again would abandon an unconfirmed trial, or start a release a
 * background check staged beside the one already on screen. The trial is
 * confirmed once, and after that first healthy frame one background check
 * stages the next release for the next cold start. Nothing here replaces a
 * running guest or restarts the app: a staged release only ever starts at the
 * next cold launch, where its first frame is a trial like any other.
 *
 * Main thread only. The store stays open for the life of the process.
 */
internal class NativeQuietUpdates(
    private val store: NativeReleaseStore,
) : RolloutUpdates {
    /** The single background check this process makes. */
    enum class Check { IDLE, CHECKING, FINISHED, FAILED }

    companion object {
        private var process: NativeQuietUpdates? = null

        /** The process's session, opening the store with [open] the first time. */
        fun shared(open: () -> NativeReleaseStore): NativeQuietUpdates = process ?: NativeQuietUpdates(open()).also { process = it }

        /** Ends the session as the process exiting would; the next view starts cold. Hosts never need this. */
        fun endProcess() {
            process?.store?.close()
            process = null
        }
    }

    var selection: NativeLaunch? = null
        private set
    var confirmed = false
        private set
    var check = Check.IDLE
        private set
    private var notice: String? = null
    private var dismissed = false
    private var announced = false
    private var revision = 0L
    private var changing = 0
    private val launching = mutableListOf<(Result<NativeLaunch>) -> Unit>()
    private val confirming = mutableListOf<(Result<Unit>) -> Unit>()
    private val observers = linkedSetOf<LeptosKitApplicationView>()

    /** A verified, eligible download, independent of the last network report. */
    val announcesUpdate: Boolean
        get() = notice != null

    fun takeAnnouncement(): Boolean = (!announced && announcesUpdate).also { if (it) announced = true }

    fun observe(view: LeptosKitApplicationView) {
        observers.add(view)
        resumed()
    }

    fun forget(view: LeptosKitApplicationView) {
        observers.remove(view)
    }

    fun resumed() {
        hideNotice()
        refreshNotice()
    }

    // Capture must leave the current notice and any pending eligibility query alone.
    override fun observeRollout(
        work: RolloutWork,
        connectivity: RolloutConnectivity,
        completion: (Result<RolloutObservation>) -> Unit,
    ) {
        if (work == RolloutWork.CaptureRecovery) {
            store.observeRollout(work, connectivity, completion)

            return
        }

        val changesWork = work != RolloutWork.Running && work != RolloutWork.SafePoint

        if (changesWork) beginChange()

        store.observeRollout(work, connectivity) { result ->
            if (changesWork) changing--
            val action = result.getOrNull()?.decision?.action

            if (result.isFailure || (work == RolloutWork.SafePoint && action != RolloutDecision.Action.ACTIVATE)) {
                hideNotice()
            } else if (changesWork || work == RolloutWork.SafePoint) {
                refreshNotice()
            }

            completion(result)
        }
    }

    override fun snoozeRollout(
        unixSeconds: Long,
        completion: (Result<Unit>) -> Unit,
    ) {
        beginChange()
        store.snoozeRollout(unixSeconds) { result ->
            changing--

            if (result.isSuccess) refreshNotice()
            completion(result)
        }
    }

    /** The release this process runs; the store selects it once. */
    fun launch(completion: (Result<NativeLaunch>) -> Unit) {
        selection?.let { return completion(Result.success(it)) }
        launching.add(completion)

        if (launching.size > 1) return
        store.launch { result ->
            result.onSuccess {
                selection = it
                confirmed = false
            }
            drain(launching, result)
        }
    }

    /** Confirms this process's launch once, however many views render it. */
    fun confirm(
        launch: NativeLaunch,
        completion: (Result<Unit>) -> Unit,
    ) {
        if (selection !== launch) return completion(Result.failure(IllegalStateException("This launch is no longer the selected release")))

        if (confirmed) return completion(Result.success(Unit))
        confirming.add(completion)

        if (confirming.size > 1) return
        store.confirm(launch) { result ->
            if (result.isSuccess && selection === launch) confirmed = true
            drain(confirming, result)
        }
    }

    /** Rejects a cold-start trial whose first frame failed; the next [launch] asks the store for the working release. */
    fun reject(
        launch: NativeLaunch,
        completion: (Result<Unit>) -> Unit,
    ) = store.reject(launch) { result ->
        if (result.isSuccess && selection === launch) {
            selection = null
            confirmed = false
        }

        completion(result)
    }

    /**
     * Starts the one background check, after the first healthy frame. It runs on
     * the release worker and only stages; the running guest is never touched.
     */
    fun checkOnce() {
        if (!confirmed || check != Check.IDLE) return
        check = Check.CHECKING
        store.sync { result ->
            check = if (result.isSuccess) Check.FINISHED else Check.FAILED
            result.onFailure { NativeLog.warn(NativeLog.BRIDGE, "background update check failed", it) }
            refreshNotice()
        }
    }

    // Invalidate before queueing work, even when an earlier positive reply is
    // already on its way to the main thread. The store owns the durable hold.
    private fun beginChange() {
        changing++
        hideNotice()
    }

    private fun hideNotice() {
        revision++
        if (notice == null) return
        notice = null
        notifyObservers()
    }

    private fun refreshNotice() {
        if (check != Check.FINISHED || dismissed || changing != 0) return
        val request = ++revision
        store.eligibleNotice { result ->
            if (request != revision) return@eligibleNotice
            result.onFailure { NativeLog.warn(NativeLog.BRIDGE, "update notice unavailable", it) }
            notice = result.getOrNull()
            notifyObservers()
        }
    }

    fun dismiss() {
        val bundle = notice ?: return
        dismissed = true
        hideNotice()
        store.dismissNotice(bundle)
    }

    private fun notifyObservers() {
        for (view in observers.toList()) view.quietUpdatesChanged()
    }

    private fun <T> drain(
        waiters: MutableList<(Result<T>) -> Unit>,
        result: Result<T>,
    ) {
        val waiting = waiters.toList()
        waiters.clear()

        for (waiter in waiting) waiter(result)
    }
}

/** One guest's dispatcher. Guest shutdown never acknowledges work in the shared installer. */
internal class NativeRolloutPlugin(
    private val updates: RolloutUpdates?,
) : NativePlugin {
    override val name = "leptoskit.rollout"
    override val methods = intArrayOf(0, 1, 2, 3, 4, 5, 6)
    private var closed = false

    override fun close() {
        closed = true
    }

    /**
     * Only a missing session gets the disabled reply. A failed identity check supplies
     * [UnavailableRollout] so the guest cannot bypass the gate. Check again after each
     * suspension because a guest may close while the installer processes its call.
     */
    override suspend fun invoke(
        method: Int,
        payload: ByteBuffer,
    ): ByteArray {
        ensureOpen()

        val session = updates ?: return byteArrayOf(0)

        if (payload.remaining() > 513) throw PluginException(PluginException.TOO_LARGE)
        val input = payload.asReadOnlyBuffer().order(ByteOrder.LITTLE_ENDIAN)

        if (method == 4) {
            if (input.remaining() != Long.SIZE_BYTES) invalid()
            val until = input.long

            if (until < 0) invalid()
            suspendCancellableCoroutine<Unit> { session.snoozeRollout(until, it::resumeWith) }
            ensureOpen()

            return byteArrayOf(1)
        }

        if (!input.hasRemaining()) invalid()
        val connectivity =
            when (input.get().toInt()) {
                0 -> RolloutConnectivity.OFFLINE
                1 -> RolloutConnectivity.ONLINE
                2 -> RolloutConnectivity.STORE_AVAILABLE
                else -> invalid()
            }

        val work = input.work(method, connectivity)
        val result =
            suspendCancellableCoroutine<RolloutObservation> {
                session.observeRollout(work, connectivity, it::resumeWith)
            }

        ensureOpen()

        return encode(result)
    }

    // Check exact bounds before dispatch so a truncated receipt can never become a legacy save.
    private fun ByteBuffer.work(
        method: Int,
        connectivity: RolloutConnectivity,
    ): RolloutWork =
        when {
            method == 0 && remaining() == 1 -> if (flag()) RolloutWork.SafePoint else RolloutWork.Running
            method == 1 && remaining() == 2 -> if (flag()) RolloutWork.InFlight(flag()) else RolloutWork.Unsaved(flag())
            method == 2 && hasRemaining() -> RolloutWork.Completed(utf8())
            method == 3 && !hasRemaining() -> RolloutWork.SavedOrRecovered
            method == 5 && !hasRemaining() && connectivity == RolloutConnectivity.OFFLINE -> RolloutWork.CaptureRecovery
            method == 6 && remaining() == 32 -> RolloutWork.AcknowledgeRecovery(utf8())
            else -> invalid()
        }

    private suspend fun ensureOpen() {
        coroutineContext.ensureActive()

        if (closed) throw PluginException(PluginException.CANCELLED)
    }

    private fun invalid(): Nothing = throw PluginException(PluginException.INVALID_ARGUMENT)

    private fun ByteBuffer.flag(): Boolean =
        when (get().toInt()) {
            0 -> false
            1 -> true
            else -> invalid()
        }

    // v1 header, then the opaque token. See leptoskit_bridge::guest::rollout.
    private fun encode(observation: RolloutObservation): ByteArray {
        val token = observation.token?.toByteArray(Charsets.UTF_8) ?: byteArrayOf()
        val output = ByteBuffer.allocate(12 + token.size).order(ByteOrder.LITTLE_ENDIAN)
        val decision = observation.decision
        output.put(1)
        output.put(
            when (decision?.action) {
                null -> 0
                RolloutDecision.Action.STAGE_SILENTLY -> 1
                RolloutDecision.Action.DEFER -> 2
                RolloutDecision.Action.WITHDRAW_STAGED -> 3
                RolloutDecision.Action.SAVE_OR_RECOVER -> 4
                RolloutDecision.Action.ACTIVATE -> 5
                RolloutDecision.Action.UPGRADE_VIA_STORE -> 6
                RolloutDecision.Action.RECOVERY -> 7
            },
        )
        output.put(
            when (decision?.urgency) {
                null, RolloutDecision.Urgency.OPTIONAL -> 0
                RolloutDecision.Urgency.GRACE -> 1
                RolloutDecision.Urgency.RESTRICT_NEW_SENSITIVE_OPERATIONS -> 2
            },
        )

        output.put(if (decision?.prompt == true) 1 else 0)
        output.putLong(decision?.deadlineUnix ?: 0L)

        output.put(token)

        return output.array()
    }
}
