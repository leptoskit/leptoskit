package dev.leptoskit.mobile

import dev.leptoskit.bridge.NativeRequest

/**
 * The app is created and registered on the UI thread, then lent to its guest
 * thread with [guestSpawn]; the guest functions post to it and take what it
 * posted without waiting. Retained jobs are independent of both.
 */
object NativeApp {
    @JvmStatic external fun create(
        wasm: ByteArray,
        dataPath: ByteArray,
        cachePath: ByteArray,
        context: Any? = null,
    ): Long

    @JvmStatic external fun destroy(app: Long)

    @JvmStatic external fun activateService(
        app: Long,
        callbacks: NativeServiceOwner,
    ): Int

    /**
     * Installs the app's declared fonts for this process from the build's
     * `fonts.json`, whose files sit under the APK's `assets/` folder: 0, or a
     * negative error. Installing the same fonts again succeeds.
     */
    @JvmStatic external fun installFonts(manifest: ByteArray): Int

    /**
     * The face of declared [family] that draws [weight] and [italic], as
     * `(face shl 16) or drawnWeight`, or -1 when the text draws in the system
     * font.
     */
    @JvmStatic external fun selectFont(
        family: Int,
        weight: Int,
        italic: Boolean,
    ): Int

    /**
     * Installs the app's `[theme]` design tokens for this process from the
     * build's `theme.json` manifest: 0, or a negative error.
     */
    @JvmStatic external fun installTheme(manifest: ByteArray): Int

    /** [measurer] is a [NativeTextMeasurer], typed loosely so this file stays free of Android classes. */
    @JvmStatic external fun setTextMeasurer(
        app: Long,
        measurer: Any,
    ): Int

    @JvmStatic external fun beginClose(app: Long): Long

    @JvmStatic external fun pollClose(owner: Long): Int

    @JvmStatic external fun releaseClose(owner: Long)

    @JvmStatic external fun plugins(app: Long): Long

    /** Offers the guest the display frame clock; call before [guestSpawn]. */
    @JvmStatic external fun enableFrames(app: Long): Int

    /**
     * Offers the guest the app's lifecycle, starting from [state], one of
     * [NativeAppState]'s; call before [guestSpawn] and report each later
     * change with [guestSetLifecycle].
     */
    @JvmStatic external fun enableLifecycle(
        app: Long,
        state: Int,
    ): Int

    /** Offers the guest real sleeps; call before [guestSpawn]. */
    @JvmStatic external fun enableTimers(app: Long): Int

    /** Installs the `leptoskit.scene3d` plugin: 1, or 0 when the app was built without 3D. */
    @JvmStatic external fun enableScene3d(app: Long): Int

    @JvmStatic external fun error(app: Long): ByteArray

    /** Writes one record through leptoskit's logger: level 1 error, 2 warn, 3 info, 4 debug. */
    @JvmStatic external fun log(
        level: Int,
        tag: ByteArray,
        message: ByteArray,
    )

    /**
     * Lends [app] to a new guest thread, which calls [notifier]'s `notified()`
     * after it posts something. Returns 0 when it cannot start.
     */
    @JvmStatic external fun guestSpawn(
        app: Long,
        notifier: Any,
    ): Long

    /** Waits for the guest's step in progress, then gives the app back to close. */
    @JvmStatic external fun guestStop(guest: Long): Int

    /** Call on each notification, before taking what the guest posted. */
    @JvmStatic external fun guestAck(guest: Long)

    @JvmStatic external fun guestStart(
        guest: Long,
        width: Float,
        height: Float,
    ): Int

    @JvmStatic external fun guestResize(
        guest: Long,
        width: Float,
        height: Float,
        dark: Boolean,
    ): Int

    @JvmStatic external fun guestEvent(
        guest: Long,
        node: Long,
        kind: Int,
        text: ByteArray,
    ): Int

    /**
     * Offers a key press to the guest before a view acts on it, and waits a
     * moment for the answer: less when the key is [typing] in a text field.
     * 1 when the guest took it, 0 when the view may have it.
     */
    @JvmStatic external fun guestKey(
        guest: Long,
        node: Long,
        press: ByteArray,
        typing: Boolean,
    ): Int

    /**
     * Whether the guest has finished every event it was sent. Ask after
     * [guestAck] and before taking transactions, which then hold every answer.
     */
    @JvmStatic external fun guestEventsSettled(guest: Long): Boolean

    @JvmStatic external fun guestFrame(
        guest: Long,
        timestampNs: Long,
        periodNs: Long,
    ): Int

    /** 1 while the guest waits for a display frame, 0 otherwise. */
    @JvmStatic external fun guestFrameRequested(guest: Long): Int

    /** Reports the app's lifecycle; Rust plugins see it before this returns. */
    @JvmStatic external fun guestSetLifecycle(
        guest: Long,
        state: Int,
    ): Int

    @JvmStatic external fun guestWake(guest: Long): Int

    /** Runs a guest step for a platform background tick, marking the wake reason. */
    @JvmStatic external fun guestWakeBackground(guest: Long): Int

    /** Offers system Back to the guest; its answer follows a notification. */
    @JvmStatic external fun guestSystemBack(guest: Long): Int

    /** The oldest answer to [guestSystemBack]: 1 went back, 2 leave, 0 none waiting. */
    @JvmStatic external fun guestTakeSystemBack(guest: Long): Int

    @JvmStatic external fun guestComplete(
        guest: Long,
        id: Long,
        error: Int,
        payload: ByteArray,
    ): Int

    @JvmStatic external fun guestCompleteWorker(
        guest: Long,
        id: Long,
        reply: Long,
    ): Int

    /** The oldest binary transaction the guest posted, or an empty array. */
    @JvmStatic external fun guestTakeRender(guest: Long): ByteArray

    /** The next platform call, with its worker and async job handles written to [jobs], or null. */
    @JvmStatic external fun guestNextRequest(
        guest: Long,
        jobs: LongArray,
    ): NativeRequest?

    @JvmStatic external fun guestNextCancelled(guest: Long): Long

    @JvmStatic external fun guestHasRive(guest: Long): Boolean

    /** Queues a Rive tick for the [visible] views; returns whether the last tick wanted another. */
    @JvmStatic external fun guestRiveTick(
        guest: Long,
        elapsed: Double,
        scale: Float,
        flags: Int,
        visible: LongArray,
    ): Int

    /** The next Rive frame's pixels, with its view, width and height written to [frame], or an empty array. */
    @JvmStatic external fun guestTakeRiveFrame(
        guest: Long,
        frame: LongArray,
    ): ByteArray

    @JvmStatic external fun guestFailed(guest: Long): Boolean

    @JvmStatic external fun guestError(guest: Long): ByteArray

    @JvmStatic external fun executeWorker(worker: Long): Long

    @JvmStatic external fun isMainThreadWorker(worker: Long): Boolean

    @JvmStatic external fun releaseWorker(worker: Long)

    @JvmStatic external fun releaseWorkerReply(reply: Long)

    @JvmStatic external fun workerCancellation(worker: Long): Long

    @JvmStatic external fun cancelWorker(token: Long)

    @JvmStatic external fun releaseWorkerCancellation(token: Long)

    @JvmStatic external fun asyncCancellation(job: Long): Long

    @JvmStatic external fun cancelAsync(token: Long)

    @JvmStatic external fun releaseAsyncCancellation(token: Long)

    @JvmStatic external fun releaseAsync(job: Long)

    @JvmStatic external fun startAsync(
        job: Long,
        completion: Any,
    )
}
