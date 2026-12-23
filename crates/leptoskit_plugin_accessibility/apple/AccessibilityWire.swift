import Foundation
import LeptosKitBridge

/// The layout shared with the Rust crate, little-endian throughout.
enum Wire {
    static let snapshotBytes = 24
    static let fieldBytes = 4
    static let flagCount = 5
    static let announcementHeaderBytes = 8
    static let longestAnnouncement = 4096

    /// Method identifiers.
    static let snapshot: UInt32 = 0
    static let waitForChange: UInt32 = 1
    static let announce: UInt32 = 2
}

/// What the person asked their device for; `nil` is what Apple doesn't say.
struct AccessibilitySettings: Equatable {
    var screenReader: Bool?
    var reduceMotion: Bool?
    var boldText: Bool?
    var increaseContrast: Bool?
    var reduceTransparency: Bool?
    var textScale: Float?

    func encoded() -> Data {
        let flags = [screenReader, reduceMotion, boldText, increaseContrast, reduceTransparency].map(flagCode)
        let scale = textScale.map(\.bitPattern) ?? 0

        return (flags + [scale]).reduce(into: Data(capacity: Wire.snapshotBytes)) { result, field in
            withUnsafeBytes(of: field.littleEndian) { result.append(contentsOf: $0) }
        }
    }
}

/// Unknown, no, and yes, in that order.
private func flagCode(_ value: Bool?) -> UInt32 {
    switch value {
    case nil: 0
    case false?: 1
    case true?: 2
    }
}

/// Something for VoiceOver to say, and whether it may interrupt.
struct Announcement: Equatable {
    let text: String
    let isAssertive: Bool

    /// Refuses what the Rust decoder refuses.
    init(_ bytes: Data) throws {
        guard bytes.count >= Wire.announcementHeaderBytes else { throw PluginError.invalidArgument }
        let urgency = bytes.field(0)
        let length = Int(bytes.field(1))

        guard length <= Wire.longestAnnouncement else { throw PluginError.tooLarge }

        guard urgency <= 1, bytes.count == Wire.announcementHeaderBytes + length,
            let text = String(data: bytes.dropFirst(Wire.announcementHeaderBytes), encoding: .utf8),
            !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { throw PluginError.invalidArgument }
        self.text = text
        isAssertive = urgency == 1
    }
}

extension Data {
    /// The little-endian u32 at `index`, counted in fields.
    func field(_ index: Int) -> UInt32 {
        withUnsafeBytes {
            UInt32(littleEndian: $0.loadUnaligned(fromByteOffset: index * Wire.fieldBytes, as: UInt32.self))
        }
    }

    /// Whether these are settings a host can have sent.
    var isSettings: Bool {
        guard count == Wire.snapshotBytes else { return false }
        let scale = field(Wire.flagCount)
        let size = Float(bitPattern: scale)

        return (0..<Wire.flagCount).allSatisfy { field($0) <= 2 } && (scale == 0 || (size.isFinite && size > 0))
    }
}
