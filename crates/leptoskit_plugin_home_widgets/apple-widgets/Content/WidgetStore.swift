import Foundation

/// The folder an app and its widget extension share: what each widget shows,
/// and the button presses the app hasn't taken yet.
///
/// With an App Group (`LeptosKitAppGroup` in both `Info.plist`s) it is in the
/// group's container. A Mac app without one keeps it in its own
/// `Application Support` folder, which the extension's sandbox is given
/// access to.
public struct WidgetStore: Sendable {
    /// A button someone pressed, and when.
    public struct Press: Equatable, Sendable {
        public let kind: String
        public let button: String
        public let at: Date

        public init(kind: String, button: String, at: Date) {
            self.kind = kind
            self.button = button
            self.at = at
        }
    }

    static let maximumPresses = 32

    private let folder: URL
    /// The notification that wakes the app when a button is pressed.
    let pressed: String

    init(folder: URL, app: String) {
        self.folder = folder
        pressed = "\(app).leptoskit-widget-press"
    }

    /// The store of the app or extension this runs in, or nil when they have
    /// nowhere to share.
    public static func current(appGroup: String? = nil) -> WidgetStore? {
        let info = { (key: String) -> String? in
            let value = Bundle.main.object(forInfoDictionaryKey: key) as? String

            return value.flatMap { $0.isEmpty ? nil : $0 }
        }

        guard let app = info("LeptosKitWidgetApp") ?? Bundle.main.bundleIdentifier else {
            return nil
        }

        let base: URL

        if let group = appGroup ?? info("LeptosKitAppGroup") {
            guard let container = FileManager.default
                .containerURL(forSecurityApplicationGroupIdentifier: group) else { return nil }
            base = container
        } else {
            #if os(macOS)
            // Inside the extension's sandbox the usual home folder is its
            // container, so ask the account for the real one.
            guard let home = getpwuid(getuid())?.pointee.pw_dir else { return nil }
            base = URL(fileURLWithPath: String(cString: home), isDirectory: true)
                .appendingPathComponent("Library/Application Support/\(app)", isDirectory: true)
            #else

            return nil
            #endif
        }

        return WidgetStore(
            folder: base.appendingPathComponent("LeptosKitWidgets", isDirectory: true), app: app
        )
    }

    // MARK: Content
    /// Stores what `kind` shows and says whether that changed.
    public func write(_ content: Data, kind: String) throws -> Bool {
        if read(kind: kind) == content { return false }
        try content.write(to: try file(kind, in: "content"), options: .atomic)

        return true
    }

    public func read(kind: String) -> Data? {
        try? Data(contentsOf: try file(kind, in: "content"))
    }

    public func remove(kind: String) throws {
        let file = try file(kind, in: "content")

        if FileManager.default.fileExists(atPath: file.path) {
            try FileManager.default.removeItem(at: file)
        }
    }

    // MARK: Presses
    /// Leaves a press for the app and wakes it if it is running.
    public func record(_ press: Press) throws {
        // One file for each, named so they sort by time, needs no lock
        // between the two processes.
        let milliseconds = Int64(press.at.timeIntervalSince1970 * 1000)
        let name = String(format: "%015lld-%@", milliseconds, UUID().uuidString)
        try Data("\(press.kind)\n\(press.button)".utf8)
            .write(to: try file(name, in: "presses"), options: .atomic)

        for old in waiting().dropLast(Self.maximumPresses) {
            try? FileManager.default.removeItem(at: old)
        }

        CFNotificationCenterPostNotification(
            CFNotificationCenterGetDarwinNotifyCenter(),
            CFNotificationName(pressed as CFString), nil, nil, true
        )
    }

    /// Takes the oldest press the app hasn't seen.
    public func takePress() -> Press? {
        for file in waiting() {
            let contents = try? String(contentsOf: file, encoding: .utf8)
            // Taken only once it is gone, so a press never runs twice.
            guard (try? FileManager.default.removeItem(at: file)) != nil,
                  let parts = contents?.split(separator: "\n", omittingEmptySubsequences: false),
                  parts.count == 2,
                  let milliseconds = Int64(file.lastPathComponent.prefix(15)),
                  parts.allSatisfy({ widgetIdentifierIsAllowed(String($0)) })
            else { continue }
            return Press(
                kind: String(parts[0]), button: String(parts[1]),
                at: Date(timeIntervalSince1970: Double(milliseconds) / 1000)
            )
        }

        return nil
    }

    /// Whether the app has yet to take a press.
    public var hasPresses: Bool { !waiting().isEmpty }

    private func waiting() -> [URL] {
        let presses = folder.appendingPathComponent("presses", isDirectory: true)
        let files = try? FileManager.default.contentsOfDirectory(
            at: presses, includingPropertiesForKeys: nil, options: .skipsHiddenFiles
        )

        return (files ?? []).sorted { $0.lastPathComponent < $1.lastPathComponent }
    }

    private func file(_ name: String, in part: String) throws -> URL {
        let directory = folder.appendingPathComponent(part, isDirectory: true)
        try FileManager.default.createDirectory(
            at: directory, withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700]
        )

        return directory.appendingPathComponent(name, isDirectory: false)
    }
}

/// Calls back on the main run loop whenever a widget's button is pressed while
/// the app is running, for as long as it is kept.
public final class WidgetPressSignal {
    private let handler: () -> Void

    public init(_ store: WidgetStore, _ handler: @escaping () -> Void) {
        self.handler = handler
        CFNotificationCenterAddObserver(
            CFNotificationCenterGetDarwinNotifyCenter(),
            Unmanaged.passUnretained(self).toOpaque(),
            { _, observer, _, _, _ in
                guard let observer else { return }
                Unmanaged<WidgetPressSignal>.fromOpaque(observer).takeUnretainedValue().handler()
            },
            store.pressed as CFString, nil, .deliverImmediately
        )
    }

    deinit {
        CFNotificationCenterRemoveEveryObserver(
            CFNotificationCenterGetDarwinNotifyCenter(),
            Unmanaged.passUnretained(self).toOpaque()
        )
    }
}
