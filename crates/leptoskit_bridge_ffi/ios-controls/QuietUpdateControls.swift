import UIKit
import LeptosKitBridge

@_silgen_name("fixture_reset") private func fixtureReset(_ mode: Int32)
@_silgen_name("fixture_quiet") private func fixtureQuiet(_ field: Int32) -> Int32
@_silgen_name("fixture_quiet_set") private func fixtureQuietSet(_ field: Int32, _ value: Int32)

/// The quiet update store's counters and switches, in NativeFixture.c order.
private enum Store: Int32 {
    case launches, syncs, confirms, rejects, abandoned
    case holdSync, holdConfirm, failSync, failBuild
    case confirmed, staged, trial
    case dirty, busy, snoozed, invalid, notices, holdNotice, opens

    var value: Int32 { fixtureQuiet(rawValue) }

    func set(_ value: Int32) { fixtureQuietSet(rawValue, value) }
}

/// Quiet code push journeys through the production application controller: the
/// running guest and the text a person typed into it survive the background
/// check, its failure, resuming and scene re-entry; a staged release only ever
/// starts at the next cold launch, where a failed first frame rolls back; other
/// configurations keep their behavior.
extension UIKitControls {
    private static let quietConfiguration = Data(IdentityControls.valid.utf8)

    func quietUpdateControls() async throws {
        fixtureReset(5)
        MobileQuietUpdates.endProcess()
        try await rejectedIdentities()
        fixtureReset(5)
        try await quietCheck()
        try await quietDismissedReopen()
        try await quietNextLaunch()
        try await quietTrialRecreation()
        try await quietFailedTrial()
        try await quietOtherConfigurations()
        MobileQuietUpdates.endProcess()
    }

    private func rejectedIdentities() async throws {
        Store.staged.set(2)
        for json in IdentityControls.rejected {
            let controller = try quietMount(Data(json.utf8))
            record(
                await until { field(controller) != nil } && controller.quiet == nil && !hasToolbar(controller),
                "an unverified binary runs the embedded guest without an update toolbar")
            let plugin = MobileRolloutPlugin(updates: controller.rollout)
            do {
                _ = try await plugin.invoke(method: 1, bytes: [0, 1, 1])
                record(false, "an unverified binary must not admit work or claim disabled updates")
            } catch PluginError.unavailable {}
            plugin.close()
            try await controller.closeAndWait()
        }
        record(
            Store.opens.value == 0 && Store.launches.value == 0 && Store.syncs.value == 0 && Store.staged.value == 2,
            "identity failure never opens a store, activates a staged guest or requests an update")
        Store.staged.set(0)
    }

    /// The first process: confirm, check in the background, announce, dismiss, re-enter.
    private func quietCheck() async throws {
        Store.holdSync.set(1)
        let first = try quietMount(Self.quietConfiguration)
        record(
            await until { field(first) != nil && Store.syncs.value == 1 },
            "quiet launch confirms its first frame, then checks once in the background")
        record(
            !hasToolbar(first) && first.quiet != nil, "quiet updates show no update toolbar or status")
        record(notice(first) == nil, "quiet updates show nothing while the check runs")

        guard let typed = field(first), let guest = first.active else {
            return record(false, "quiet launch exposes an editable guest field")
        }

        edit(typed, "draft")
        resume()
        record(
            first.active === guest && typed.text == "draft" && Store.launches.value == 1,
            "resuming during the check keeps the running guest and its edits")
        guard let session = first.quiet else { return record(false, "missing quiet session") }
        let begin = Task { try await session.observeRollout(.inFlight(sensitive: true), connectivity: .offline) }
        record(await until { session.changing == 1 }, "a hold starts before the delayed download returns")
        Store.holdSync.set(0)
        let token = try await begin.value.token
        record(token == "one" && notice(first) == nil, "a delayed download never announces during protected work")
        try await quietHold(first, session)
        record(
            first.active === guest && field(first) === typed && typed.text == "draft"
                && first.children.count == 1 && first.pending == nil,
            "staging never starts, swaps or reloads the running guest")
        record(
            Store.launches.value == 1 && Store.confirms.value == 1 && Store.syncs.value == 1,
            "the store launched, confirmed and checked exactly once")
        quietNoticeAccessibility(first)
        let observation = try await first.rollout?.observeRollout(.safePoint, connectivity: .offline)
        record(
            observation?.decision?.action == .recovery && observation?.decision?.urgency == .grace
                && observation?.decision?.deadlineUnix == 4_000_000_000 && observation?.decision?.prompt == false,
            "the controller exposes a typed offline grace decision")
        try await first.rollout?.snoozeRollout(until: 4_000_000_000)
        record(notice(first) == nil && Store.snoozed.value == 1, "snoozing hides an eligible download")
        let plugin = MobileRolloutPlugin(updates: first.rollout)
        let response = try await plugin.invoke(method: 0, bytes: [0, 1])
        record(
            response == Data([1, 7, 1, 0, 0, 40, 107, 238, 0, 0, 0, 0]),
            "guest receives the offline grace deadline in little-endian seconds")
        let snoozed = try await plugin.invoke(method: 4, bytes: Array(response.dropFirst(4)))
        record(snoozed == Data([1]), "guest can snooze optional interruptions")
        try await quietRecovery(plugin, expected: response)
        plugin.close()
        let disabled = try await MobileRolloutPlugin(updates: nil).invoke(method: 0, bytes: [0, 1])
        record(disabled == Data([0]), "a disabled track explicitly allows the legacy path")
        record(first.active === guest && Store.launches.value == 1, "observing and snoozing leave the guest running")

        resume()
        record(
            first.active === guest && Store.launches.value == 1 && first.pending == nil,
            "resuming with a staged release keeps the running guest")

        try await session.snoozeRollout(until: 0)
        record(await until { notice(first) != nil }, "clearing a snooze rechecks without syncing")
        tap(notice(first)?.dismiss)
        record(await until { notice(first) == nil }, "dismissing hides the notice")
        resume()
        record(
            notice(first) == nil && Store.syncs.value == 1 && Store.launches.value == 1
                && first.active === guest && typed.text == "draft",
            "after dismissal, resuming shows nothing, checks nothing and keeps the edits")

        try await first.closeAndWait()
        let second = try quietMount(Self.quietConfiguration)
        record(await until { field(second) != nil }, "a recreated scene runs the process's release")
        record(
            Store.launches.value == 1 && Store.confirms.value == 1 && Store.syncs.value == 1
                && Store.abandoned.value == 0 && second.quiet?.selection?.metadata.build == 1,
            "scene re-entry neither launches, confirms nor checks again, nor runs the staged release")
        record(notice(second) == nil, "a dismissed notice stays hidden in a recreated scene")
        try await second.closeAndWait()
    }

    private func quietRecovery(_ plugin: MobileRolloutPlugin, expected: Data) async throws {
        let disabled = MobileRolloutPlugin(updates: nil)
        let receipt = Array("0123456789abcdef0123456789abcdef".utf8)
        let captureMethod: UInt32 = 5
        let acknowledgeMethod: UInt32 = 6
        let offline: [UInt8] = [0]

        for (method, payload) in [(captureMethod, offline), (acknowledgeMethod, offline + receipt)] {
            let reply = try await disabled.invoke(method: method, bytes: payload)
            record(reply == Data([0]), "disabled recovery never acknowledges a save")
        }

        let capture = try await plugin.invoke(method: captureMethod, bytes: offline)
        let header = [UInt8(1)] + Array(repeating: 0, count: 11)
        record(capture == Data(header + receipt), "guest receives a receipt")
        let invalid = offline + Array(repeating: UInt8.max, count: receipt.count)

        for (method, payload) in [(captureMethod, [0, 1]), (acknowledgeMethod, offline), (acknowledgeMethod, invalid)] {
            try await expectInvalid(plugin, method: method, bytes: payload)
        }

        let saved = try await plugin.invoke(method: acknowledgeMethod, bytes: offline + capture.dropFirst(header.count))
        record(saved == expected, "guest returns the captured receipt with its acknowledgement")
    }

    private func expectInvalid(_ plugin: MobileRolloutPlugin, method: UInt32, bytes: [UInt8]) async throws {
        do {
            _ = try await plugin.invoke(method: method, bytes: bytes)
            record(false, "malformed recovery request reached the store")
        } catch PluginError.invalidArgument {
            record(true, "guest rejects malformed recovery requests")
        }
    }

    private func quietHold(_ first: LeptosKitApplicationController, _ session: MobileQuietUpdates) async throws {
        let edit = try await session.observeRollout(.unsaved(sensitive: false), connectivity: .offline)
        _ = try await session.observeRollout(.completed(token: "one"), connectivity: .offline)
        record(edit.token == "two" && notice(first) == nil, "one completion leaves overlapping edits protected")
        _ = try await session.observeRollout(.completed(token: "two"), connectivity: .offline)
        record(notice(first) == nil && Store.dirty.value == 1, "completion alone leaves the hold in place")
        _ = try await session.observeRollout(.savedOrRecovered, connectivity: .offline)
        record(await until { notice(first) != nil }, "only explicit recovery makes the notice eligible")
        let before = Store.notices.value
        Store.holdNotice.set(1)
        resume()
        record(await until { Store.notices.value > before }, "resume rechecks the signed decision")
        let begin = Task { try await session.observeRollout(.inFlight(sensitive: true), connectivity: .offline) }
        record(await until { session.changing == 1 }, "a new operation invalidates the outstanding reply")
        Store.holdNotice.set(0)
        _ = try await begin.value
        record(notice(first) == nil, "a delayed eligible reply never reveals a stale card")
        _ = try await session.observeRollout(.completed(token: "one"), connectivity: .offline)
        Store.invalid.set(1)
        _ = try await session.observeRollout(.savedOrRecovered, connectivity: .offline)
        let count = Store.notices.value
        resume()
        record(await until { Store.notices.value > count } && notice(first) == nil, "invalid policy stays quiet")
        Store.invalid.set(0)
        resume()
        record(await until { notice(first) != nil } && !session.takeAnnouncement(), "resume never repeats speech")
    }

    private func quietDismissedReopen() async throws {
        MobileQuietUpdates.endProcess()
        Store.dirty.set(1)
        let reopened = try quietMount(Self.quietConfiguration)
        record(await until { reopened.quiet?.check == .finished }, "a held download stays staged across restart")
        let count = Store.notices.value
        _ = try await reopened.rollout?.observeRollout(.savedOrRecovered, connectivity: .offline)
        record(await until { Store.notices.value > count }, "recovered guest rechecks the same bundle")
        _ = try await reopened.rollout?.observeRollout(.running, connectivity: .offline)
        record(
            notice(reopened) == nil && Store.staged.value == 2 && Store.confirmed.value == 1,
            "the same dismissed bundle stays hidden after a cold start and recovery")
        try await reopened.closeAndWait()
    }

    /// The next process runs the staged build as a trial; a failed check stays silent.
    private func quietNextLaunch() async throws {
        MobileQuietUpdates.endProcess()
        Store.failSync.set(1)
        let next = try quietMount(Self.quietConfiguration)
        record(
            await until { Store.confirmed.value == 2 && field(next) != nil },
            "the next cold launch installs the staged release and confirms its first frame")
        record(
            next.quiet?.selection?.metadata.build == 2 && Store.abandoned.value == 0,
            "the staged release runs as this process's selection")

        guard let typed = field(next), let guest = next.active else {
            return record(false, "the next launch exposes an editable guest field")
        }

        edit(typed, "second draft")
        record(await until { next.quiet?.check == .failed }, "the next process checks once more")
        record(
            notice(next) == nil && next.active === guest && typed.text == "second draft"
                && !hasErrorLabel(next),
            "a failed check shows nothing and keeps the running guest's edits")
        try await next.closeAndWait()
        Store.failSync.set(0)
    }

    /// A scene recreated mid-trial confirms that same trial instead of abandoning it.
    private func quietTrialRecreation() async throws {
        MobileQuietUpdates.endProcess()
        Store.staged.set(3)
        Store.holdConfirm.set(1)
        let launches = Store.launches.value, confirms = Store.confirms.value
        let interrupted = try quietMount(Self.quietConfiguration)
        record(
            await until { Store.confirms.value == confirms + 1 }, "a trial reaches confirmation")
        interrupted.close()
        let resumed = try quietMount(Self.quietConfiguration)
        Store.holdConfirm.set(0)
        record(
            await until { Store.confirmed.value == 3 && field(resumed) != nil },
            "a scene recreated mid-trial shows the same trial once it is confirmed")
        record(
            Store.abandoned.value == 0 && Store.launches.value == launches + 1
                && Store.confirms.value == confirms + 1 && Store.rejects.value == 0,
            "recreation mid-trial never abandons, relaunches or confirms the trial twice")
        try await interrupted.closeAndWait()
        record(
            await until { notice(resumed) != nil } && resumed.pending == nil && resumed.children.count == 1,
            "the next staged release is announced without starting it")
        try await resumed.closeAndWait()
    }

    /// A staged release whose first frame fails at cold start rolls back to the working one.
    private func quietFailedTrial() async throws {
        MobileQuietUpdates.endProcess()
        Store.failSync.set(1)
        Store.failBuild.set(4)
        let rejects = Store.rejects.value, launches = Store.launches.value
        let failing = try quietMount(Self.quietConfiguration)
        record(
            await until { Store.rejects.value == rejects + 1 && field(failing) != nil },
            "a cold-start trial that fails its first frame is rejected and the working release runs")
        record(
            Store.confirmed.value == 3 && Store.launches.value == launches + 2 && Store.abandoned.value == 0
                && failing.quiet?.selection?.metadata.build == 3 && failing.children.count == 1,
            "rollback joins the failed guest and confirms the working release")
        record(
            !hasErrorLabel(failing) && !hasToolbar(failing) && notice(failing) == nil,
            "rollback shows no diagnostics or update control")
        try await failing.closeAndWait()
        Store.failBuild.set(0)
        Store.failSync.set(0)
    }

    /// Disabled and legacy configurations never reach the quiet session.
    private func quietOtherConfigurations() async throws {
        MobileQuietUpdates.endProcess()
        let launches = Store.launches.value, syncs = Store.syncs.value
        let disabled = try quietMount(Data(#"{"enabled":false,"track":{"name":"production"}}"#.utf8))
        record(
            await until { field(disabled) != nil },
            "a disabled configuration with a track runs the bundled guest")
        record(
            disabled.quiet == nil && !hasToolbar(disabled) && notice(disabled) == nil
                && Store.launches.value == launches,
            "a disabled configuration shows no update control and never opens the store")
        try await disabled.closeAndWait()

        for (configuration, name) in [
            (#"{"enabled":true}"#, "without a track"), (#"{"enabled":true,"track":"production"}"#, "with a track name")
        ] {
            let legacy = try quietMount(Data(configuration.utf8))
            record(
                await until { field(legacy) != nil } && legacy.quiet == nil && hasToolbar(legacy),
                "an enabled configuration \(name) keeps the update toolbar")
            try await legacy.closeAndWait()
        }

        record(
            Store.syncs.value == syncs, "disabled and legacy scenes never check for updates in the background")
    }

    private func quietMount(_ configuration: Data) throws -> LeptosKitApplicationController {
        let controller = try LeptosKitApplicationController(
            embedded: Data("fixture".utf8), configuration: configuration, register: { _, _, _ in })
        window?.rootViewController = controller
        controller.loadViewIfNeeded()
        window?.layoutIfNeeded()

        return controller
    }

    private func quietNoticeAccessibility(_ controller: LeptosKitApplicationController) {
        guard let notice = notice(controller) else { return record(false, "the notice is a real view") }
        controller.view.layoutIfNeeded()
        record(
            notice.superview === controller.view && notice.window != nil && !notice.isHidden,
            "the notice sits above the guest in the window")
        let labels = quietDescendants(notice).compactMap { ($0 as? UILabel)?.text }
        record(
            labels.contains(MobileUpdateNotice.message)
                && notice.dismiss.accessibilityLabel == "Dismiss"
                && !quietDescendants(notice).contains { $0 is UIButton && $0 !== notice.dismiss },
            "the notice announces a download and offers only Dismiss")
        let bottom = notice.convert(notice.bounds, to: controller.view).maxY
        record(
            bottom <= controller.view.safeAreaLayoutGuide.layoutFrame.maxY,
            "the notice stays above the bottom safe area")
    }

    private func notice(_ controller: UIViewController) -> MobileUpdateNotice? {
        quietDescendants(controller.view).compactMap { $0 as? MobileUpdateNotice }.first
    }

    private func field(_ controller: LeptosKitApplicationController) -> UITextField? {
        guard let active = controller.active else { return nil }

        return quietDescendants(active.view).compactMap { $0 as? UITextField }.first
    }

    private func hasToolbar(_ controller: UIViewController) -> Bool {
        quietDescendants(controller.view).contains {
            ["leptoskit-update-action", "leptoskit-update-status"].contains($0.accessibilityIdentifier)
        }
    }

    private func hasErrorLabel(_ controller: UIViewController) -> Bool {
        quietDescendants(controller.view).contains { $0.accessibilityIdentifier == "leptoskit-error" }
    }

    private func edit(_ field: UITextField, _ text: String) {
        field.text = text
        field.sendActions(for: .editingChanged)
    }

    private func tap(_ button: UIButton?) {
        guard let button else { return record(false, "the notice has a dismiss action") }
        button.sendActions(for: .touchUpInside)
    }

    private func resume() {
        for name in [
            UIApplication.didEnterBackgroundNotification, UIApplication.willEnterForegroundNotification,
            UIApplication.didBecomeActiveNotification
        ] {
            NotificationCenter.default.post(name: name, object: UIApplication.shared)
        }
    }

    private func quietDescendants(_ view: UIView) -> [UIView] {
        [view] + view.subviews.flatMap { quietDescendants($0) }
    }
}
