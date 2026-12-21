package dev.leptoskit.mobile

import android.app.Activity
import android.app.Application
import android.content.Context
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.view.Window
import android.view.WindowInsetsController
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import dev.leptoskit.bridge.NativeBridge
import dev.leptoskit.bridge.NativeDispatcher
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch

/**
 * Native update controls and guest lifecycle. Runtime policy, signatures and
 * release selection stay inside Rust; only owned Wasm reaches the UI thread.
 *
 * With `enabled` alone, `codepush.json` gives this view its own update bar. With a
 * `track` object as well, updates are quiet: the process session in
 * [NativeQuietUpdates] selects and confirms one release at cold start, checks
 * once in the background, and this view only says a staged release can install at
 * the next start. Quiet views never replace their running guest.
 */
class LeptosKitApplicationView(
    context: Context,
    private val embedded: ByteArray,
    configuration: ByteArray,
    private val register: (Long, NativeDispatcher) -> Unit,
) : LinearLayout(context),
    AutoCloseable {
    private companion object {
        const val UPDATE_GUTTER_DP = 16
        const val LIGHT_LUMINANCE = 0.5f
    }

    private val guests = FrameLayout(context)
    private val status = TextView(context)
    private val action = Button(context)
    private var releases: NativeReleases? = null

    /** The process's quiet update session, shared with every recreated Activity. */
    private var quiet: NativeQuietUpdates? = null
    private val blocked: Boolean

    /** Shared across Activities on enabled release tracks. Null for legacy and development hosts. */
    val rollout: RolloutUpdates?
        get() = if (blocked) UnavailableRollout else quiet

    private fun registerGuest(
        bridge: Long,
        dispatcher: NativeDispatcher,
    ) {
        register(bridge, dispatcher)
        dispatcher.register(bridge, NativeRolloutPlugin(rollout))
    }

    /** Holds the guests and, above them, the quiet update notice. */
    private var quietStage: FrameLayout? = null
    private var notice: NativeUpdateNotice? = null
    private var development: NativeDevelopmentGuests? = null
    private var runningGuest = ByteArray(0)
    private var current: LeptosKitView? = null
        set(value) {
            field = value
            paintCanvas()
        }
    private val window = (context as? Activity)?.window

    @Suppress("DEPRECATION")
    private val themeBars = window?.let { SystemBars(it.statusBarColor, it.navigationBarColor) }

    /** Whether the window's launch screen background has been replaced. */
    private var launchScreenEnded = false
    private var pending: LeptosKitView? = null
    private val retiring = mutableSetOf<LeptosKitView>()
    private var closed = false
    private var staged = false
    private var busy = false
    private var generation = 0L
    private var recoveryFailure: Throwable? = null
    private val lifecycle = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val closeCompletion = CompletableDeferred<Unit>()
    private val transitions = mutableSetOf<Job>()

    /** Breadcrumbs for the activity's pause and resume, for reading a failure's log. */
    private val lifecycleLog =
        (context as? Activity)?.let { activity ->
            ActivityLifecycleLog(activity) { quiet?.resumed() }.also { activity.application.registerActivityLifecycleCallbacks(it) }
        }

    private fun transition(block: suspend () -> Unit) {
        val task = lifecycle.launch { block() }
        transitions.add(task)
        task.invokeOnCompletion { transitions.remove(task) }
    }

    init {
        orientation = VERTICAL
        // Target SDK 35 draws edge to edge; keep the update bar and guest clear of system bars.
        fitsSystemWindows = true
        val developmentUrl = NativeDevelopmentGuests.url(context)
        // The worker must open the same bytes we checked, even if the caller reuses its array.
        val settings = configuration.copyOf()
        val mode = NativeUpdateMode.resolve(settings, developmentUrl != null) { InstalledPackage.read(context) }
        blocked = mode == NativeUpdateMode.BLOCKED

        if (mode == NativeUpdateMode.LEGACY) {
            status.contentDescription = "leptoskit-update-status"
            status.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
            action.contentDescription = "leptoskit-update-action"
            action.isAllCaps = false
            val gutter = (UPDATE_GUTTER_DP * resources.displayMetrics.density).toInt()
            status.setPadding(gutter, gutter / 2, gutter, 0)
            action.text = "Check for update"

            action.setOnClickListener { if (staged) activate() else download() }

            // The update bar keeps the light theme it was designed for whatever
            // colour the guest paints the canvas.
            val bar = LinearLayout(context)
            bar.orientation = VERTICAL
            bar.setBackgroundColor(Color.WHITE)
            bar.addView(status, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
            bar.addView(action, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
            addView(bar, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
        }

        if (mode == NativeUpdateMode.QUIET) {
            val stage = FrameLayout(context)
            stage.addView(guests, FrameLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
            addView(stage, LayoutParams(LayoutParams.MATCH_PARENT, 0, 1f))
            quietStage = stage
        } else {
            addView(guests, LayoutParams(LayoutParams.MATCH_PARENT, 0, 1f))
        }

        val session =
            mode.session {
                NativeReleases(context.noBackupFilesDir.resolve("leptoskit-updates"), embedded, settings).apply {
                    open { opened -> opened.onFailure { NativeLog.warn(NativeLog.BRIDGE, "Cannot open updates", it) } }
                }
            }
        if (session != null) {
            quiet = session
            session.observe(this)
            activate()
        } else if (mode == NativeUpdateMode.LEGACY) {
            val owner = NativeReleases(context.noBackupFilesDir.resolve("leptoskit-updates"), embedded, settings)
            releases = owner
            setBusy(true, "Loading application…")
            owner.open { result ->
                result.fold({ activate() }, { runBundledIfIdle("Cannot open updates", it) })
            }
        } else {
            NativeBridge.load()
            // Before the first app, so every guest `leptoskit dev` sends reports to its hub.
            if (!blocked) NativeDevtools.configure(context)
            val wasm = NativeUpdates.entry(embedded)
            runningGuest = wasm

            try {
                current = adopt(LeptosKitView(context, wasm, register = ::registerGuest))
                guests.addView(current, FrameLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
            } catch (error: Exception) {
                // A plugin that cannot start, or a guest that cannot load:
                // say why on screen rather than close the app.
                guests.addView(NativeFailureView.create(context, NativeApplicationTeardown.message(error)))

                if (error is NativeApplicationInitializationFailure) transition { joinInitialization(error) }
            }

            if (!blocked) development = developmentUrl?.let { NativeDevelopmentGuests(it, wasm, ::reload) }
        }
    }

    private fun setBusy(
        value: Boolean,
        message: String,
    ) {
        busy = value
        status.text = message
        action.isEnabled = !value
        action.text = if (staged) "Activate update" else "Check for update"
    }

    /**
     * The update store failed before any guest ran. The store-shipped guest still
     * works without it, so run that rather than leave the window empty.
     */
    private fun runBundledIfIdle(
        prefix: String,
        error: Throwable,
    ) {
        if (closed || current != null || pending != null) {
            showError(prefix, error)

            return
        }

        showError(prefix, error)
        action.isEnabled = false
        try {
            NativeBridge.load()
            val view = adopt(LeptosKitView(context, NativeUpdates.entry(embedded), register = ::registerGuest))
            current = view

            guests.addView(view, FrameLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        } catch (failure: Exception) {
            showError("Cannot start application", NativeApplicationTeardown.retain(error, failure))

            // Without an update bar the reason goes to the log, and the person gets a plain sentence.
            if (quiet != null) guests.addView(NativeFailureView.create(context, "This app could not open. Close it and try again."))
        }
    }

    private fun showError(
        prefix: String,
        error: Throwable,
    ) {
        NativeLog.error(NativeLog.BRIDGE, prefix, error)
        setBusy(false, "$prefix: ${NativeApplicationTeardown.message(error)}")
    }

    private fun download() {
        if (closed || busy) return
        recoveryFailure = null
        setBusy(true, "Checking for update…")
        releases?.sync { result ->
            result.fold(
                { report ->
                    staged = report.staged
                    setBusy(false, report.message)
                },
                { showError("Update failed", it) },
            )
        }
    }

    private fun activate() {
        if (closed || pending != null) return
        val session = quiet

        if (session != null) {
            // A quiet view starts a release only while nothing runs: it never swaps a live guest.
            if (current != null) return
            setBusy(true, "Starting application…")
            // The session outlives this view, so its answer can arrive after close.
            session.launch { result ->
                if (!closed) result.fold({ mount(it) }, { runBundledIfIdle("Cannot launch application", it) })
            }

            return
        }

        val owner = releases ?: return
        setBusy(true, "Starting application…")
        owner.launch { result ->
            result.fold({ mount(it) }, { runBundledIfIdle("Cannot launch application", it) })
        }
    }

    /** Keep a candidate hidden until first render confirms it, joining failed construction. */
    private fun mount(launch: NativeLaunch) {
        if (closed) return
        val token = ++generation
        try {
            val view =
                adopt(
                    LeptosKitView(
                        context,
                        launch.wasm,
                        onReady = { confirm(launch, token) },
                        onFailure = { recover(launch, token, it) },
                        register = ::registerGuest,
                    ),
                )
            pending = view

            if (current != null) {
                view.alpha = 0f

                view.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
            }

            guests.addView(view, 0, FrameLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        } catch (error: Exception) {
            transition { recoverInitialization(launch, token, error) }
        }
    }

    private suspend fun recoverInitialization(
        launch: NativeLaunch,
        token: Long,
        error: Exception,
    ) {
        if (error is NativeApplicationInitializationFailure) joinInitialization(error)

        recover(launch, token, error)
    }

    private suspend fun joinInitialization(error: NativeApplicationInitializationFailure) {
        NativeApplicationTeardown.retain(error, NativeApplicationTeardown.join { error.join() })
    }

    private fun confirm(
        launch: NativeLaunch,
        token: Long,
    ) {
        if (closed || token != generation || pending == null) return
        val view = pending ?: return
        val completion = { result: Result<Unit> ->
            if (!closed && token == generation && pending === view) {
                result.fold(
                    { transition { promote(launch, token, view) } },
                    { recover(launch, token, it) },
                )
            }
        }
        val session = quiet

        if (session != null) session.confirm(launch, completion) else releases?.confirm(launch, completion)
    }

    private suspend fun promote(
        launch: NativeLaunch,
        token: Long,
        view: LeptosKitView,
    ) {
        if (closed || token != generation || pending !== view) return
        val previous = current
        previous?.let { retiring.add(it) }
        val cleanup = NativeApplicationTeardown.join(previous)
        retire(previous)

        if (closed || token != generation || pending !== view) return
        expose(launch, view, cleanup)
    }

    private fun adopt(view: LeptosKitView): LeptosKitView {
        view.onCanvasChanged = { if (it === current) paintCanvas() }

        return view
    }

    /**
     * Paint the current guest's root background behind the system bars, as a
     * browser paints the root element's background across the whole canvas,
     * with bar icons that contrast with it. Without one, keep the theme's.
     */
    private fun paintCanvas() {
        val color = current?.canvas

        if (color == null) background = null else setBackgroundColor(color)

        // The window has no decor, and so no bars, until this view is attached.
        if (!isAttachedToWindow) return
        val window = window ?: return
        val bars = themeBars ?: return
        val light = color == null || Color.luminance(color) > LIGHT_LUMINANCE
        window.useLightSystemBars(light)

        // Before Android 15's enforced edge-to-edge, the bars draw their own colour.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.VANILLA_ICE_CREAM) {
            @Suppress("DEPRECATION")
            window.statusBarColor = color ?: bars.status
            @Suppress("DEPRECATION")
            window.navigationBarColor = color ?: bars.navigation
        }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        paintCanvas()
    }

    private fun retire(view: LeptosKitView?) {
        view?.let { guests.removeView(it) }
        retiring.remove(view)

        if (current === view) current = null
    }

    private fun expose(
        launch: NativeLaunch,
        view: LeptosKitView,
        cleanup: Exception?,
    ) {
        pending = null
        current = view
        view.alpha = 1f
        view.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_AUTO

        view.bringToFront()
        staged = false
        endLaunchScreen()
        val warning = recoveryFailure?.let { NativeApplicationTeardown.retain(it, cleanup) } ?: cleanup
        recoveryFailure = null
        val running = "Running ${launch.version} (${launch.build})"
        val session = quiet

        if (session != null) {
            // Quiet updates keep recovery and cleanup details in the log, off the screen.
            setBusy(false, running)
            NativeLog.info(NativeLog.BRIDGE, running)
            warning?.let { NativeLog.warn(NativeLog.BRIDGE, "$running; cleanup reported", it) }
            session.checkOnce()
            quietUpdatesChanged()
        } else if (warning == null) {
            setBusy(false, running)
        } else {
            showError("$running; cleanup reported", warning)
        }
    }

    /**
     * Before Android 12 the launch screen leptoskit makes from `app.launch_screen` is the window's
     * background. Once the app has drawn, the theme's own background colour replaces it, so it
     * never shows through a transparent screen. Android 12 and later remove their splash screen
     * themselves.
     */
    private fun endLaunchScreen() {
        if (launchScreenEnded) return
        launchScreenEnded = true

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) return
        val window = window ?: return

        @Suppress("DiscouragedApi")
        if (resources.getIdentifier("leptoskit_launch", "drawable", context.packageName) == 0) return
        val value = android.util.TypedValue()
        val background =
            if (context.theme.resolveAttribute(android.R.attr.colorBackground, value, true)) value.data else Color.WHITE
        window.setBackgroundDrawable(android.graphics.drawable.ColorDrawable(background))
    }

    private fun recover(
        launch: NativeLaunch,
        token: Long,
        error: Throwable,
    ) {
        if (closed || token != generation) return
        val recovery = ++generation
        val failed = pending
        failed?.let { retiring.add(it) }
        pending = null
        staged = false

        val owner = releases

        if (owner == null && quiet == null) return

        setBusy(true, "Recovering application…")
        transition { rejectAfterJoin(owner, launch, recovery, failed, error) }
    }

    /** Reject only after the failed guest joins; generation guards every delayed callback. */
    private suspend fun rejectAfterJoin(
        owner: NativeReleases?,
        launch: NativeLaunch,
        token: Long,
        failed: LeptosKitView?,
        error: Throwable,
    ) {
        val cleanup = NativeApplicationTeardown.join(failed)
        retire(failed)

        if (closed || token != generation) return
        val diagnostic = NativeApplicationTeardown.retain(error, cleanup)
        recoveryFailure = diagnostic
        try {
            val answer = { result: Result<Unit> -> reportRejection(result, launch, token, error) }
            val session = quiet

            if (session != null) session.reject(launch, answer) else owner?.reject(launch, answer)
        } catch (failure: Exception) {
            if (!closed && token == generation) {
                runBundledIfIdle("Cannot recover application", NativeApplicationTeardown.retain(diagnostic, failure))
            }
        }
    }

    private fun reportRejection(
        result: Result<Unit>,
        launch: NativeLaunch,
        token: Long,
        error: Throwable,
    ) {
        if (closed || token != generation) return
        result.fold(
            { if (current == null && launch.candidate) activate() else showError("Update could not start", error) },
            { runBundledIfIdle("Cannot recover application", NativeApplicationTeardown.retain(error, it)) },
        )
    }

    /** Present a verified download without interrupting the running guest. */
    internal fun quietUpdatesChanged() {
        val session = quiet ?: return
        val stage = quietStage ?: return

        if (closed) return
        val announce = session.announcesUpdate && current != null && pending == null
        val shown = notice

        if (announce && shown == null) {
            notice = NativeUpdateNotice(context, session.takeAnnouncement(), session::dismiss).also { it.present(stage) }
        } else if (!announce && shown != null) {
            stage.removeView(shown)
            notice = null
        }
    }

    /**
     * Follows a development guest the companion app scanned or pasted. Only a private http or https
     * URL is accepted; release builds still refuse the unsigned module inside the follower.
     */
    fun followDevelopmentGuest(url: String): Boolean {
        if (closed || Looper.myLooper() != Looper.getMainLooper()) return false
        if (!url.startsWith("http://") && !url.startsWith("https://")) return false
        if (url.any { it == '?' || it == '#' || it == '@' }) return false
        development?.close()
        development = NativeDevelopmentGuests(url, runningGuest, ::reload)
        return true
    }

    /**
     * Mounts a guest from leptoskit dev hidden behind the running one and swaps them once it
     * renders, so a reload never shows an empty screen. A newer guest replaces a candidate that has
     * not rendered yet.
     */
    private fun reload(wasm: ByteArray) {
        if (closed) return
        runningGuest = wasm
        val token = ++generation
        pending?.let { stale ->
            pending = null
            retiring.add(stale)
            transition {
                NativeApplicationTeardown.join(stale)
                retire(stale)
            }
        }
        var candidate: LeptosKitView? = null
        try {
            val view =
                adopt(
                    LeptosKitView(
                        context,
                        wasm,
                        onReady = { transition { promoteDevelopment(token) } },
                        onFailure = { developmentFailed(candidate, it) },
                        register = ::registerGuest,
                    ),
                )
            candidate = view
            pending = view

            view.alpha = 0f
            view.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
            guests.addView(view, 0, FrameLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        } catch (error: Exception) {
            reportDevelopment(error)

            if (error is NativeApplicationInitializationFailure) transition { joinInitialization(error) }
        }
    }

    private suspend fun promoteDevelopment(token: Long) {
        if (closed || token != generation) return
        val view = pending ?: return
        val previous = current
        previous?.let { retiring.add(it) }
        val cleanup = NativeApplicationTeardown.join(previous)
        retire(previous)

        if (closed || token != generation || pending !== view) return
        pending = null
        current = view
        view.alpha = 1f
        view.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_AUTO
        view.bringToFront()
        NativeLog.info(NativeLog.BRIDGE, "leptoskit dev: reloaded")
        cleanup?.let { NativeLog.warn(NativeLog.BRIDGE, "leptoskit dev: previous guest cleanup", it) }
    }

    /** A candidate that fails keeps the running guest; a running guest that fails shows why. */
    private fun developmentFailed(
        view: LeptosKitView?,
        error: Exception,
    ) {
        reportDevelopment(error)

        if (closed || view == null) return

        if (view === pending) {
            pending = null
            retiring.add(view)
            transition {
                NativeApplicationTeardown.join(view)
                retire(view)
            }
        } else if (view === current) {
            view.addView(NativeFailureView.create(context, NativeApplicationTeardown.message(error)))
        }
    }

    private fun reportDevelopment(error: Throwable) {
        val message = "leptoskit dev: ${NativeApplicationTeardown.message(error)}"
        NativeLog.error(NativeLog.BRIDGE, "leptoskit dev", error)
        Toast.makeText(context, message, Toast.LENGTH_LONG).show()
    }

    /**
     * Offers Android system Back to the running guest, which pops its file
     * router through `leptoskit_system_back` when it can; see
     * [LeptosKitView.offerSystemBack]. [answer] runs later, on the main thread:
     * true when the guest went back, false when the activity should leave.
     * With no guest running, such as while an update loads or an error shows,
     * it runs at once with false.
     */
    fun offerSystemBack(answer: (Boolean) -> Unit) {
        val view = current

        if (view == null) answer(false) else view.offerSystemBack(answer)
    }

    override fun close() {
        check(Looper.myLooper() == Looper.getMainLooper()) { "Application close requires the main thread" }

        if (closed) return
        closed = true
        lifecycleLog?.let { it.activity.application.unregisterActivityLifecycleCallbacks(it) }
        development?.close()
        development = null
        // The process keeps the quiet session and its store for the next Activity.
        quiet?.forget(this)
        notice = null
        ++generation
        val views = (listOfNotNull(pending, current) + retiring).distinct()

        for (view in views) view.close()
        pending = null
        current = null
        guests.removeAllViews()
        val owner = releases

        releases = null
        val joining = transitions.toList()
        lifecycle.launch { finishClose(views, joining, owner) }
    }

    private suspend fun finishClose(
        views: List<LeptosKitView>,
        joining: List<Job>,
        owner: NativeReleases?,
    ) {
        var failure: Exception? = null
        try {
            failure = joinViews(views)
            joining.joinAll()
        } finally {
            owner?.close()

            if (failure == null) closeCompletion.complete(Unit) else closeCompletion.completeExceptionally(failure)
            lifecycle.cancel()
        }
    }

    /** Join every retained guest and preserve all failures for the unload caller. */
    private suspend fun joinViews(views: List<LeptosKitView>): Exception? {
        var failure: Exception? = null

        for (view in views) failure = joinView(view, failure)

        return failure
    }

    private suspend fun joinView(
        view: LeptosKitView,
        previous: Exception?,
    ): Exception? {
        try {
            view.closeAndJoin()
        } catch (error: Exception) {
            if (previous == null) return error
            previous.addSuppressed(error)
        }

        return previous
    }

    /** Returns after guest services and native plugin jobs have joined. */
    suspend fun closeAndJoin() {
        close()
        closeCompletion.await()
    }
}

private class SystemBars(
    val status: Int,
    val navigation: Int,
)

/** Dark icons on light bars, light icons on dark ones. */
private fun Window.useLightSystemBars(light: Boolean) {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        val mask =
            WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
                WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS

        insetsController?.setSystemBarsAppearance(if (light) mask else 0, mask)

        return
    }

    @Suppress("DEPRECATION")
    val flags = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
    @Suppress("DEPRECATION")
    decorView.systemUiVisibility =
        if (light) decorView.systemUiVisibility or flags else decorView.systemUiVisibility and flags.inv()
}

/** Logs one activity's pause and resume at info level. */
private class ActivityLifecycleLog(
    val activity: Activity,
    private val onResume: () -> Unit,
) : Application.ActivityLifecycleCallbacks {
    override fun onActivityResumed(resumed: Activity) {
        if (resumed === activity) {
            NativeLog.info(NativeLog.BRIDGE, "resumed")
            onResume()
        }
    }

    override fun onActivityPaused(paused: Activity) {
        if (paused === activity) NativeLog.info(NativeLog.BRIDGE, "paused")
    }

    override fun onActivityCreated(
        created: Activity,
        state: Bundle?,
    ) {}

    override fun onActivityStarted(started: Activity) {}

    override fun onActivityStopped(stopped: Activity) {}

    override fun onActivitySaveInstanceState(
        saved: Activity,
        state: Bundle,
    ) {}

    override fun onActivityDestroyed(destroyed: Activity) {}
}

/**
 * The development companion asks the running activity to follow a guest URL.
 * The application view registers itself by being in the activity's hierarchy.
 */
object DevelopmentSession {
    fun follow(
        context: Context,
        url: String,
    ): Boolean {
        val activity = context as? Activity ?: return false
        val root = activity.window?.decorView ?: return false
        return find(root)?.followDevelopmentGuest(url) == true
    }

    private fun find(view: View): LeptosKitApplicationView? {
        if (view is LeptosKitApplicationView) return view
        if (view !is ViewGroup) return null
        for (index in 0 until view.childCount) {
            find(view.getChildAt(index))?.let { return it }
        }
        return null
    }
}
