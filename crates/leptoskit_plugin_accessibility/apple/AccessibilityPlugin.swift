import Foundation
import LeptosKitBridge

#if canImport(UIKit)
    import UIKit
#elseif canImport(AppKit)
    import AppKit
#endif

/// The person's accessibility settings, with one cancellable change waiter, and announcements for VoiceOver.
@MainActor
public final class AccessibilityPlugin: NativePlugin {
    public let name = "accessibility"
    public let methods: [UInt32] = [Wire.snapshot, Wire.waitForChange, Wire.announce]
    private var closed = false
    private var pending: CheckedContinuation<Data, any Error>?
    private var pendingID: UUID?
    private var previous = Data()
    private var observers: [@MainActor () -> Void] = []

    public init() {}

    /// Reads the settings, waits for the next different ones, or has VoiceOver say something.
    public func invoke(method: UInt32, payload: NativeBuffer) async throws -> Data {
        guard !closed else { throw PluginError.cancelled }
        let bytes = payload.withUnsafeBytes { Data($0) }

        switch method {
        case Wire.snapshot:
            guard bytes.isEmpty else { throw PluginError.invalidArgument }

            return AccessibilitySettings.current.encoded()
        case Wire.waitForChange:
            return try await changeCall(bytes)
        case Wire.announce:
            say(try Announcement(bytes))

            return Data()
        default:
            throw PluginError.unavailable
        }
    }

    public func close() {
        closed = true
        finish(.failure(PluginError.cancelled))
    }

    /**
     Answers the first settings that differ from the caller's last ones. Nothing
     suspends between reserving the waiter and installing the observers, so a
     change cannot slip into that gap.
     */
    private func changeCall(_ expected: Data) async throws -> Data {
        guard expected.isSettings else { throw PluginError.invalidArgument }

        guard pending == nil else { throw PluginError.busy }

        try Task.checkCancellation()
        let identifier = UUID()

        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                pending = continuation
                pendingID = identifier
                previous = expected
                observe()
                changed()
            }
        } onCancel: { [weak self] in
            Task { @MainActor in
                self?.cancel(identifier: identifier)
            }
        }
    }

    /// Finishes only this call; a newer waiter may already own the slot.
    private func cancel(identifier: UUID) {
        guard pendingID == identifier else { return }

        finish(.failure(CancellationError()))
    }

    /// Resumes the waiter once, and only when a setting actually differs.
    private func changed() {
        guard pending != nil else { return }
        let current = AccessibilitySettings.current.encoded()

        if current != previous { finish(.success(current)) }
    }

    /// Answers the waiting caller once, then removes the observers it installed.
    private func finish(_ result: Result<Data, any Error>) {
        guard let continuation = pending else { return }
        pending = nil
        pendingID = nil
        observers.forEach { stop in stop() }
        observers.removeAll()
        previous.removeAll(keepingCapacity: false)
        continuation.resume(with: result)
    }

    private func observe(_ name: Notification.Name, in center: NotificationCenter) {
        let observer = center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.changed() }
        }
        observers.append { center.removeObserver(observer) }
    }
}

#if canImport(UIKit)
    extension AccessibilityPlugin {
        private func observe() {
            let names = [
                UIAccessibility.voiceOverStatusDidChangeNotification,
                UIAccessibility.reduceMotionStatusDidChangeNotification,
                UIAccessibility.boldTextStatusDidChangeNotification,
                UIAccessibility.darkerSystemColorsStatusDidChangeNotification,
                UIAccessibility.reduceTransparencyStatusDidChangeNotification,
                UIContentSizeCategory.didChangeNotification
            ]
            names.forEach { observe($0, in: .default) }
        }

        /// Low waits for what VoiceOver is saying, and high interrupts it.
        private func say(_ announcement: Announcement) {
            let priority: UIAccessibilityPriority = announcement.isAssertive ? .high : .low
            UIAccessibility.post(
                notification: .announcement,
                argument: NSAttributedString(
                    string: announcement.text, attributes: [.accessibilitySpeechAnnouncementPriority: priority]))
        }
    }

    extension AccessibilitySettings {
        /// The size of iOS's body text at the standard setting.
        private static let body: CGFloat = 17

        @MainActor static var current: Self {
            Self(
                screenReader: UIAccessibility.isVoiceOverRunning,
                reduceMotion: UIAccessibility.isReduceMotionEnabled,
                boldText: UIAccessibility.isBoldTextEnabled,
                increaseContrast: UIAccessibility.isDarkerSystemColorsEnabled,
                reduceTransparency: UIAccessibility.isReduceTransparencyEnabled,
                textScale: Float(UIFontMetrics(forTextStyle: .body).scaledValue(for: body) / body))
        }
    }
#elseif canImport(AppKit)
    extension AccessibilityPlugin {
        private func observe() {
            let workspace = NSWorkspace.shared
            observe(
                NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, in: workspace.notificationCenter)
            let voiceOver = workspace.observe(\.isVoiceOverEnabled) { [weak self] _, _ in
                Task { @MainActor in self?.changed() }
            }
            observers.append { voiceOver.invalidate() }
        }

        /// Medium waits for what VoiceOver is saying, and high interrupts it.
        private func say(_ announcement: Announcement) {
            let priority: NSAccessibilityPriorityLevel = announcement.isAssertive ? .high : .medium
            let app = NSApplication.shared
            NSAccessibility.post(
                element: app.keyWindow ?? app.mainWindow ?? app as Any,
                notification: .announcementRequested,
                userInfo: [.announcement: announcement.text, .priority: priority.rawValue])
        }
    }

    extension AccessibilitySettings {
        /// macOS has no text size or bold text setting for every app.
        @MainActor static var current: Self {
            let workspace = NSWorkspace.shared

            return Self(
                screenReader: workspace.isVoiceOverEnabled,
                reduceMotion: workspace.accessibilityDisplayShouldReduceMotion,
                boldText: nil,
                increaseContrast: workspace.accessibilityDisplayShouldIncreaseContrast,
                reduceTransparency: workspace.accessibilityDisplayShouldReduceTransparency,
                textScale: nil)
        }
    }
#endif
