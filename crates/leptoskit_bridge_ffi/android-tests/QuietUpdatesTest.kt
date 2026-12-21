package dev.leptoskit.mobile

import android.widget.Button
import android.widget.FrameLayout
import android.widget.TextView
import dev.leptoskit.bridge.PluginException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.runBlocking
import sun.misc.Unsafe
import java.lang.reflect.InvocationTargetException
import java.nio.ByteBuffer
import java.util.concurrent.ConcurrentLinkedQueue

/*
 * Quiet code push through the production NativeQuietUpdates session and
 * LeptosKitApplicationView methods, with a deterministic update store whose
 * state outlives the session as the store directory does. Answers are queued
 * and delivered only when a check calls `answer`, like main-thread posts from
 * the release worker. Built and run like ServiceRecoveryTest.
 */

private val allocator =
    Unsafe::class.java.getDeclaredField("theUnsafe").let {
        it.isAccessible = true
        it.get(null) as Unsafe
    }

private fun <T : Any> allocate(type: Class<T>): T = checkNotNull(type.cast(allocator.allocateInstance(type)))

private fun put(
    target: Any,
    name: String,
    value: Any?,
) {
    target.javaClass
        .getDeclaredField(name)
        .apply { isAccessible = true }
        .set(target, value)
}

private fun get(
    target: Any,
    name: String,
): Any? =
    target.javaClass
        .getDeclaredField(name)
        .apply { isAccessible = true }
        .get(target)

private fun invoke(
    target: Any,
    name: String,
    vararg args: Any?,
): Any? {
    val method = target.javaClass.declaredMethods.single { it.name == name }
    method.isAccessible = true

    return try {
        method.invoke(target, *args)
    } catch (error: InvocationTargetException) {
        throw checkNotNull(error.cause)
    }
}

private const val RECEIPT = "0123456789abcdef0123456789abcdef"

/** The store directory: one confirmed build, an optional staged build and an optional trial. */
private class Disk {
    var confirmed = 1L
    var staged = 0L
    var trial = 0L
    var abandoned = 0
    var dirty = false
    var snoozed = false
    var dismissed: String? = null
}

private class Store(
    private val disk: Disk,
) : NativeReleaseStore {
    private val answers = ArrayDeque<() -> Unit>()
    var launches = 0
    var confirms = 0
    var rejects = 0
    var syncs = 0
    var failSync = false
    var invalid = false
    private val active = mutableSetOf<String>()
    var closed = false
    val observations = mutableListOf<RolloutWork>()

    /** Delivers the answers queued so far, as the main thread would; later ones wait for the next call. */
    fun answer() {
        val queued = answers.toList()
        answers.clear()

        for (delivery in queued) delivery()
    }

    override fun launch(completion: (Result<NativeLaunch>) -> Unit) {
        launches += 1

        // Launching again abandons an unconfirmed trial, as the real store does.
        if (disk.trial != 0L) {
            disk.abandoned += 1
            disk.trial = 0
        }
        val candidate = disk.staged != 0L && !disk.dirty && !disk.snoozed
        val build = if (candidate) disk.staged else disk.confirmed

        if (candidate) {
            disk.trial = disk.staged
            disk.staged = 0
        }
        val launch = NativeLaunch(byteArrayOf(), "receipt-$launches".toByteArray(), "$build", build, candidate)
        answers.add { completion(Result.success(launch)) }
    }

    override fun confirm(
        launch: NativeLaunch,
        completion: (Result<Unit>) -> Unit,
    ) {
        confirms += 1

        if (disk.trial != 0L) {
            disk.confirmed = disk.trial
            disk.trial = 0
        }
        answers.add { completion(Result.success(Unit)) }
    }

    override fun reject(
        launch: NativeLaunch,
        completion: (Result<Unit>) -> Unit,
    ) {
        rejects += 1
        disk.trial = 0
        answers.add { completion(Result.success(Unit)) }
    }

    override fun sync(completion: (Result<NativeSync>) -> Unit) {
        syncs += 1

        if (failSync) {
            answers.add { completion(Result.failure(IllegalStateException("registry unreachable"))) }

            return
        }

        if (disk.staged == 0L) disk.staged = disk.confirmed + 1
        val staged = disk.staged
        answers.add { completion(Result.success(NativeSync(true, "$staged", staged, NativeContract.VERIFIED))) }
    }

    override fun eligibleNotice(completion: (Result<String?>) -> Unit) {
        // Snapshot on the worker. A hold can arrive before delivery on the UI thread.
        val eligible = !disk.dirty && !disk.snoozed && disk.staged != 0L
        val hash = "bundle-${disk.staged}".takeIf { eligible && it != disk.dismissed }
        val result = if (invalid) Result.failure(IllegalStateException("expired policy")) else Result.success(hash)
        answers.add { completion(result) }
    }

    override fun dismissNotice(bundle: String) {
        disk.dismissed = bundle
    }

    // Capture returns the wire receipt without adding a grant or clearing the fake disk.
    override fun observeRollout(
        work: RolloutWork,
        connectivity: RolloutConnectivity,
        completion: (Result<RolloutObservation>) -> Unit,
    ) {
        observations.add(work)
        check(connectivity == RolloutConnectivity.OFFLINE)

        if (work == RolloutWork.CaptureRecovery) {
            check(active.isEmpty())
            answers.add { completion(Result.success(RolloutObservation(null, RECEIPT))) }

            return
        }

        val decision = RolloutDecision(RolloutDecision.Action.RECOVERY, RolloutDecision.Urgency.GRACE, 4_000_000_000L, false)
        val token =
            when (work) {
                is RolloutWork.InFlight -> "test-token"
                is RolloutWork.Unsaved -> "edit"
                else -> null
            }

        if (token != null) {
            check(active.add(token))
            disk.dirty = true
        }

        if (work is RolloutWork.Completed) check(active.remove(work.token))

        if (work == RolloutWork.SavedOrRecovered || work is RolloutWork.AcknowledgeRecovery) {
            if (work is RolloutWork.AcknowledgeRecovery) check(work.receipt == RECEIPT)
            check(active.isEmpty())
            disk.dirty = false
        }

        answers.add { completion(Result.success(RolloutObservation(decision, token))) }
    }

    override fun snoozeRollout(
        unixSeconds: Long,
        completion: (Result<Unit>) -> Unit,
    ) {
        check(unixSeconds == 4_000_000_000L || unixSeconds == 0L)
        disk.snoozed = unixSeconds != 0L
        answers.add { completion(Result.success(Unit)) }
    }

    override fun close() {
        closed = true
    }
}

private fun guest(): LeptosKitView {
    val turns = ConcurrentLinkedQueue<() -> Unit>()
    val service = NativeServiceOwner({ turns.add(it) }, { 1 }, {}, null)
    service.close(1)
    service.finishAdmission()

    while (true) (turns.poll() ?: break).invoke()
    val view = allocate(LeptosKitView::class.java)
    put(view, "closeStarted", true)
    put(view, "closingJobs", emptyList<Job>())
    put(view, "services", service)
    put(view, "renderer", allocate(NativeWidgetRenderer::class.java))

    return view
}

/** A production application view in quiet mode, as an Activity's onCreate leaves it. */
private fun application(session: NativeQuietUpdates): LeptosKitApplicationView {
    val outer = allocate(LeptosKitApplicationView::class.java)
    put(outer, "guests", allocate(FrameLayout::class.java))
    put(outer, "status", allocate(TextView::class.java))
    put(outer, "action", allocate(Button::class.java))
    put(outer, "retiring", mutableSetOf<LeptosKitView>())
    put(outer, "transitions", mutableSetOf<Job>())
    put(outer, "lifecycle", CoroutineScope(SupervisorJob() + Dispatchers.Unconfined))
    put(outer, "closeCompletion", CompletableDeferred<Unit>())
    put(outer, "generation", 1L)
    put(outer, "quiet", session)
    session.observe(outer)

    return outer
}

/** The session's launch, answering the store if it has to ask. */
private fun selected(
    session: NativeQuietUpdates,
    store: Store,
): NativeLaunch {
    var selection: NativeLaunch? = null
    session.launch { selection = it.getOrThrow() }
    store.answer()

    return checkNotNull(selection)
}

/** Shows [launch] in [outer] as its first frame would, through the production confirm and promotion. */
private suspend fun showFirstFrame(
    outer: LeptosKitApplicationView,
    store: Store,
    launch: NativeLaunch,
): LeptosKitView {
    val view = guest()
    put(outer, "pending", view)
    invoke(outer, "confirm", launch, 1L)
    store.answer()
    check(get(outer, "current") === view && get(outer, "pending") == null)

    return view
}

private suspend fun guestRollout(
    updates: RolloutUpdates,
    store: Store,
) = coroutineScope {
    val plugin = NativeRolloutPlugin(updates)
    val probe = byteArrayOf(0, 1)
    val expected = byteArrayOf(1, 7, 1, 0, 0, 40, 107, -18, 0, 0, 0, 0)
    check(NativeRolloutPlugin(null).invoke(0, ByteBuffer.wrap(probe)).contentEquals(byteArrayOf(0)))
    val answer = async(start = CoroutineStart.UNDISPATCHED) { plugin.invoke(0, ByteBuffer.wrap(probe)) }
    check(!answer.isCompleted)
    store.answer()
    check(answer.await().contentEquals(expected))
    val snooze = async(start = CoroutineStart.UNDISPATCHED) { plugin.invoke(4, ByteBuffer.wrap(expected.copyOfRange(4, 12))) }
    store.answer()
    check(snooze.await().contentEquals(byteArrayOf(1)))

    suspend fun call(
        method: Int,
        bytes: ByteArray,
    ): ByteArray {
        val pending = async(start = CoroutineStart.UNDISPATCHED) { plugin.invoke(method, ByteBuffer.wrap(bytes)) }
        store.answer()

        return pending.await()
    }
    val begin = byteArrayOf(0, 1, 1)
    val grant = call(1, begin)
    check(grant.contentEquals(expected + "test-token".toByteArray()))
    check(store.observations.last() == RolloutWork.InFlight(true))
    call(2, byteArrayOf(0) + grant.copyOfRange(12, grant.size))
    check(store.observations.last() == RolloutWork.Completed("test-token"))
    call(3, byteArrayOf(0))
    check(store.observations.last() == RolloutWork.SavedOrRecovered)

    val captureMethod = 5
    val acknowledgeMethod = 6
    val receipt = call(captureMethod, byteArrayOf(0))
    check(receipt.contentEquals(byteArrayOf(1) + ByteArray(11) + RECEIPT.toByteArray()))
    val saved = byteArrayOf(0) + receipt.copyOfRange(12, receipt.size)
    check(call(acknowledgeMethod, saved).contentEquals(expected))
    check(store.observations.last() == RolloutWork.AcknowledgeRecovery(RECEIPT))
    val disabled = NativeRolloutPlugin(null)
    check(disabled.invoke(captureMethod, ByteBuffer.wrap(byteArrayOf(0))).contentEquals(byteArrayOf(0)))
    check(disabled.invoke(acknowledgeMethod, ByteBuffer.wrap(saved)).contentEquals(byteArrayOf(0)))
    val invalid = byteArrayOf(0) + ByteArray(RECEIPT.length) { -1 }

    for ((method, bytes) in listOf(captureMethod to probe, acknowledgeMethod to byteArrayOf(0), acknowledgeMethod to invalid)) {
        try {
            plugin.invoke(method, ByteBuffer.wrap(bytes))
            error("malformed recovery request reached the store")
        } catch (error: PluginException) {
            check(error.code == PluginException.INVALID_ARGUMENT)
        }
    }

    val before = store.observations.size
    val cancelled = async(start = CoroutineStart.UNDISPATCHED) { plugin.invoke(1, ByteBuffer.wrap(begin)) }
    cancelled.cancelAndJoin()
    store.answer()
    check(cancelled.isCancelled)
    check(store.observations.drop(before) == listOf(RolloutWork.InFlight(true)))
    val pending =
        async(start = CoroutineStart.UNDISPATCHED) {
            try {
                plugin.invoke(0, ByteBuffer.wrap(probe))
                error("closed guest returned a reply")
            } catch (error: PluginException) {
                check(error.code == PluginException.CANCELLED)
            }
        }
    plugin.close()
    store.answer()
    pending.await()
    check(!store.closed)
    println("PASS rollout guest distinguishes disabled, waits for observations and snooze, suppresses cancelled and closed replies")
}

private fun noticeDecisions(
    session: NativeQuietUpdates,
    store: Store,
) {
    fun observe(work: RolloutWork) {
        session.observeRollout(work, RolloutConnectivity.OFFLINE) { check(it.isSuccess) }
    }
    observe(RolloutWork.InFlight(true))
    store.answer() // Delayed sync followed by admission.
    store.answer()
    check(session.check == NativeQuietUpdates.Check.FINISHED && !session.announcesUpdate)
    observe(RolloutWork.Unsaved(false))
    observe(RolloutWork.Completed("test-token"))
    store.answer()
    store.answer()
    check(!session.announcesUpdate)
    observe(RolloutWork.Completed("edit"))
    store.answer()
    store.answer()
    check(!session.announcesUpdate)
    println("PASS delayed staging, overlapping work and completion without recovery stay quiet")
    observe(RolloutWork.SavedOrRecovered)
    store.answer()
    check(!session.announcesUpdate)
    observe(RolloutWork.InFlight(true))
    store.answer() // Deliver the stale positive result before the new admission.
    check(!session.announcesUpdate)
    observe(RolloutWork.Completed("test-token"))
    observe(RolloutWork.SavedOrRecovered)
    store.answer()
    store.answer()
    check(session.announcesUpdate && session.takeAnnouncement())
    println("PASS new work invalidates an outstanding eligible reply, recovery permits one announcement")
    observe(RolloutWork.Unsaved(false))
    check(!session.announcesUpdate)
    observe(RolloutWork.Completed("edit"))
    observe(RolloutWork.SavedOrRecovered)
    store.invalid = true
    store.answer()
    store.answer()
    check(!session.announcesUpdate)
    store.invalid = false
    session.resumed()
    store.answer()
    check(session.announcesUpdate && !session.takeAnnouncement())
    session.snoozeRollout(4_000_000_000L) { it.getOrThrow() }
    check(!session.announcesUpdate)
    store.answer()
    store.answer()
    check(!session.announcesUpdate)
    session.snoozeRollout(0) { it.getOrThrow() }
    store.answer()
    store.answer()
    check(session.announcesUpdate && !session.takeAnnouncement() && store.syncs == 1)
    check(store.observations.none { it == RolloutWork.SafePoint })
    println("PASS invalid policy and snooze hide the card, no repeated speech, prompt consumption or second sync")
}

private suspend fun installedIdentity() {
    val apk = InstalledPackage("dev.leptoskit.test", "1.0.0", 1)
    val valid =
        """
        {"enabled":true,"runtime":{"host":{"platform":"android"}},
         "track":{"package_id":"dev.leptoskit.test","native_version":"1.0.0","native_build":1,
                  "logical_channel":"milestone","distribution":"internal"}}
        """.trimIndent()
    val disk = Disk().apply { staged = 2 }
    val store = Store(disk)
    val rejected =
        listOf(
            valid.replace(apk.id, "dev.leptoskit.other"),
            valid.replace(apk.version, "1.0.1"),
            valid.replace("android", "ios"),
            valid.replace("package_id", "missing"),
            valid.replace("runtime", "missing"),
            """{"enabled":true,"track":{}}""",
            """{"enabled":true,"track":[]}""",
            """{"enabled":true,"channel":"native-v1-missing"}""",
            "{",
        ) + listOf("2", "1.0", "true", "null", "\"1\"").map { valid.replace("\"native_build\":1", "\"native_build\":" + it) }

    fun mode(
        json: String,
        development: Boolean = false,
    ) = NativeUpdateMode.resolve(json.toByteArray(), development) { apk }

    check(mode(valid) == NativeUpdateMode.QUIET)
    check(mode(valid, true) == NativeUpdateMode.QUIET)
    check(NativeUpdateMode.resolve(valid.toByteArray(), false) { null } == NativeUpdateMode.BLOCKED)
    check(mode("""{"enabled":false,"track":{}}""") == NativeUpdateMode.DISABLED)
    check(mode("""{"enabled":true}""") == NativeUpdateMode.LEGACY)
    check(mode("""{"enabled":true,"track":"production"}""") == NativeUpdateMode.LEGACY)
    check(mode("""{"enabled":true}""", true) == NativeUpdateMode.DISABLED)
    for (json in rejected) {
        val result = mode(json)
        check(result == NativeUpdateMode.BLOCKED && mode(json, true) == NativeUpdateMode.BLOCKED)
        check(result.session { error("opened a store before verifying the APK") } == null)
    }
    val session = checkNotNull(mode(valid).session { store })
    val view = application(session)
    put(view, "blocked", true)
    val plugin = NativeRolloutPlugin(view.rollout)
    try {
        plugin.invoke(1, ByteBuffer.wrap(byteArrayOf(0, 1, 1)))
        error("unverified APK admitted work or claimed disabled updates")
    } catch (error: PluginException) {
        check(error.code == PluginException.UNAVAILABLE)
    }
    for (json in rejected) {
        check(mode(json).session { store } == null)
    }
    check(store.launches == 0 && store.syncs == 0 && disk.staged == 2L && store.observations.isEmpty())
    NativeQuietUpdates.endProcess()
    println("PASS installed APK identity, mismatches, unavailable package, disabled and legacy, no store or rollout bypass")
}

private suspend fun firstProcess(disk: Disk) {
    val store = Store(disk)
    val session = NativeQuietUpdates.shared { store }
    val first = application(session)
    var answered = 0
    session.launch { answered += 1 }
    session.launch { answered += 1 }
    store.answer()
    check(store.launches == 1 && answered == 2)
    println("PASS two views starting together share one store launch")

    val launch = selected(session, store)
    val running = showFirstFrame(first, store, launch)
    check(store.confirms == 1 && session.confirmed && store.syncs == 1)
    check(session.check == NativeQuietUpdates.Check.CHECKING && !session.announcesUpdate)
    println("PASS the first healthy frame confirms once, then starts one background check")

    // Activity callbacks during the check: nothing reaches the store or the guest.
    first.quietUpdatesChanged()
    session.checkOnce()
    check(store.syncs == 1 && store.launches == 1 && get(first, "current") === running)
    println("PASS resuming during the check keeps the running guest and checks nothing more")

    noticeDecisions(session, store)
    check(get(first, "current") === running && get(first, "pending") == null && store.launches == 1)
    println("PASS staging announces the release for the next start and never replaces the running guest")

    val rollout = checkNotNull(first.rollout)
    session.dismiss()
    check(!session.announcesUpdate && disk.dismissed == "bundle-2")
    println("PASS dismissing hides the notice and leaves the release for the next launch")
    guestRollout(rollout, store)
    var observed: RolloutDecision? = null
    rollout.observeRollout(RolloutWork.SafePoint, RolloutConnectivity.OFFLINE) { observed = it.getOrThrow().decision }
    check(observed == null)
    store.answer()
    val decision = checkNotNull(observed)
    check(decision.action == RolloutDecision.Action.RECOVERY && decision.urgency == RolloutDecision.Urgency.GRACE)
    var snoozed = false
    rollout.snoozeRollout(checkNotNull(decision.deadlineUnix)) {
        it.getOrThrow()
        snoozed = true
    }
    store.answer()
    check(snoozed && get(first, "current") === running && store.launches == 1)
    println("PASS the view observes and snoozes on the shared store without relaunching")

    invoke(first, "activate")
    check(store.launches == 1 && get(first, "pending") == null && get(first, "current") === running)
    println("PASS a view with a running guest never starts another launch")

    // Rotation: the old Activity closes, a new one renders the same selection.
    first.closeAndJoin()
    check(!store.closed)
    val second = application(session)
    val again = selected(session, store)
    check(again === launch)
    showFirstFrame(second, store, again)
    session.checkOnce()
    check(store.launches == 1 && store.confirms == 1 && store.syncs == 1 && disk.abandoned == 0)
    check(!session.announcesUpdate && session.selection?.build == 1L)
    println("PASS a recreated Activity runs the same release, neither launches, confirms nor checks again, and stays dismissed")
    second.closeAndJoin()
}

private suspend fun dismissedReopen(disk: Disk) {
    NativeQuietUpdates.endProcess()
    val store = Store(disk)
    val session = NativeQuietUpdates.shared { store }
    val outer = application(session)
    check(disk.dirty && disk.snoozed)
    val running = showFirstFrame(outer, store, selected(session, store))
    store.answer()
    store.answer()
    check(!session.announcesUpdate && disk.confirmed == 1L && disk.staged == 2L)
    session.observeRollout(RolloutWork.SavedOrRecovered, RolloutConnectivity.OFFLINE) { check(it.isSuccess) }
    session.snoozeRollout(0) { it.getOrThrow() }
    store.answer()
    store.answer()
    check(!session.announcesUpdate && !disk.dirty && !disk.snoozed)
    check(store.syncs == 1 && store.launches == 1 && get(outer, "current") === running)
    outer.closeAndJoin()
    println("PASS the same dismissed bundle stays hidden across a cold start and successful recovery")
}

private suspend fun nextProcess(disk: Disk) {
    NativeQuietUpdates.endProcess()
    val store = Store(disk)
    val session = NativeQuietUpdates.shared { store }
    val outer = application(session)
    val trial = selected(session, store)
    check(trial.candidate && trial.build == 2L)

    // The Activity is recreated before the trial's first frame.
    outer.closeAndJoin()
    val recreated = application(session)
    check(selected(session, store) === trial)
    store.failSync = true
    val running = showFirstFrame(recreated, store, trial)
    check(disk.confirmed == 2L && disk.abandoned == 0 && store.launches == 1 && store.confirms == 1)
    println("PASS the next cold launch runs the staged release, and recreation mid-trial confirms that same trial")

    store.answer()
    check(session.check == NativeQuietUpdates.Check.FAILED && !session.announcesUpdate)
    check(get(recreated, "current") === running)
    println("PASS a failed background check stays silent and keeps the running guest")
    recreated.closeAndJoin()
}

/** A staged release whose first frame fails at cold start is rejected, and the working release is launched. */
private suspend fun failedTrial(disk: Disk) {
    NativeQuietUpdates.endProcess()
    disk.staged = 3
    val store = Store(disk)
    val session = NativeQuietUpdates.shared { store }
    val outer = application(session)
    val trial = selected(session, store)
    check(trial.candidate && trial.build == 3L)
    val failed = guest()
    put(outer, "pending", failed)
    invoke(outer, "recover", trial, 1L, IllegalStateException("first frame failed"))
    store.answer()
    check(store.rejects == 1 && disk.trial == 0L && disk.confirmed == 2L && disk.abandoned == 0)
    check(store.launches == 2 && session.selection == null && !session.confirmed)
    check(get(outer, "current") == null && get(outer, "pending") == null)
    println("PASS a cold-start trial that fails is rejected after its guest joins, then the working release is launched")

    outer.closeAndJoin()
    store.answer()
    check(session.selection?.build == 2L && get(outer, "pending") == null)
    println("PASS a launch answered after its view closed mounts nothing")
}

private fun closedProcess() {
    NativeQuietUpdates.endProcess()
    val store = Store(Disk())
    NativeQuietUpdates.shared { store }
    NativeQuietUpdates.endProcess()
    check(store.closed)
    println("PASS ending the process closes the store the session opened")
}

fun main() =
    runBlocking {
        installedIdentity()
        val disk = Disk()
        firstProcess(disk)
        dismissedReopen(disk)
        nextProcess(disk)
        failedTrial(disk)
        closedProcess()
    }
