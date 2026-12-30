import Foundation

/// Why published widget bytes could not be read.
public enum WidgetContentError: Error {
    case malformed
    case tooLarge
}

/// Everything one widget shows, decoded from what the app published. The Rust
/// side is `leptoskit_plugin_home_widgets::layout::Widget`.
public struct WidgetContent: Equatable, Sendable {
    public static let maximumBytes = 64 * 1024

    public let kind: String
    public let link: URL?
    public let background: WidgetPaint?
    /// The first picture shows at once, and each later one from its date on.
    public let pictures: [WidgetPicture]

    public init(_ data: Data) throws {
        guard data.count <= Self.maximumBytes else { throw WidgetContentError.tooLarge }
        var reader = WidgetReader(data)

        guard try reader.u32() == 1 else { throw WidgetContentError.malformed }
        kind = try reader.identifier()
        link = try reader.link()
        background = try reader.paint()
        let count = try reader.count(maximum: 9)

        guard count > 0 else { throw WidgetContentError.malformed }
        var pictures: [WidgetPicture] = []

        for _ in 0..<count {
            let picture = try reader.picture()

            if let previous = pictures.last {
                guard picture.from > previous.from else { throw WidgetContentError.malformed }
            } else {
                guard picture.from == .distantPast else { throw WidgetContentError.malformed }
            }

            pictures.append(picture)
        }

        try reader.finish()
        self.pictures = pictures
    }

    /// What shows at `date` and every later change, in order.
    public func pictures(from date: Date) -> [WidgetPicture] {
        let current = pictures.lastIndex { $0.from <= date } ?? 0

        return Array(pictures[current...])
    }
}

/// One picture of a widget: a layout for each size the app described.
public struct WidgetPicture: Equatable, Sendable {
    public let from: Date
    let layouts: [WidgetSize: WidgetNode]

    /// The layout at `size`. A home-screen size without one takes the next
    /// smaller that has one; a Lock Screen size has its own shape, so nothing
    /// stands in for it.
    public func layout(at size: WidgetSize) -> WidgetNode? {
        if let exact = layouts[size] { return exact }

        guard size.rawValue <= WidgetSize.extraLarge.rawValue else { return nil }
        return (0..<size.rawValue).reversed().lazy
            .compactMap { WidgetSize(rawValue: $0).flatMap { layouts[$0] } }
            .first
    }
}

public enum WidgetSize: UInt32, Sendable {
    case small, medium, large, extraLarge, lockInline, lockCircular, lockRectangular
}

/// A colour for light surfaces and one for dark ones, as `0xAARRGGBB`.
public struct WidgetPaint: Equatable, Sendable {
    public let light: UInt32
    public let dark: UInt32
}

public enum WidgetTextStyle: UInt32, Sendable {
    case body, headline, display, caption, label
}

public enum WidgetAlign: UInt32, Sendable {
    case start, center, end
}

public enum WidgetIcon: UInt32, Sendable, CaseIterable {
    case dot, play, pause, stop, save, clock, microphone, waveform, warning
    case check, upload, location, forward, lock, refresh

    /// The SF Symbol that draws it.
    public var symbol: String {
        switch self {
        case .dot: "circle.fill"
        case .play: "play.fill"
        case .pause: "pause.fill"
        case .stop: "stop.fill"
        case .save: "square.and.arrow.down"
        case .clock: "clock"
        case .microphone: "mic.fill"
        case .waveform: "waveform"
        case .warning: "exclamationmark.triangle.fill"
        case .check: "checkmark"
        case .upload: "arrow.up"
        case .location: "location.fill"
        case .forward: "chevron.forward"
        case .lock: "lock.fill"
        case .refresh: "arrow.clockwise"
        }
    }
}

public struct WidgetButton: Equatable, Sendable {
    public let id: String
    public let label: String
    public let spoken: String
    public let icon: WidgetIcon?
    /// Whether a press opens the app, at `link` when there is one.
    public let opens: Bool
    public let link: URL?
    public let ink: WidgetPaint?
    public let surface: WidgetPaint?
    public let edge: WidgetPaint?
}

public struct WidgetText: Equatable, Sendable {
    public let value: String
    public let style: WidgetTextStyle
    public let paint: WidgetPaint?
    public let lines: Int
    public let isPrivate: Bool
}

public struct WidgetStack: Equatable, Sendable {
    public let isRow: Bool
    public let gap: Double
    public let align: WidgetAlign
    public let children: [WidgetNode]
}

public struct WidgetNode: Equatable, Sendable {
    public enum Kind: Equatable, Sendable {
        case stack(WidgetStack)
        case text(WidgetText)
        case symbol(WidgetIcon, WidgetTextStyle, WidgetPaint?)
        case progress(Double, WidgetPaint?)
        case button(WidgetButton)
        case spacer
    }

    public let kind: Kind
    /// Whether it shares what its parent has left along the parent's axis.
    public let fill: Bool
}

/// HTTP(S) or an app's own scheme; never one that runs or reads something.
public func widgetLinkIsAllowed(_ link: String) -> Bool {
    guard !link.unicodeScalars.contains(where: { $0.value < 32 || $0.value == 127 }),
          let separator = link.firstIndex(of: ":"),
          separator > link.startIndex,
          link.index(after: separator) < link.endIndex
    else { return false }

    let scheme = link[..<separator].lowercased()

    guard let first = scheme.utf8.first, (97...122).contains(first),
          scheme.utf8.allSatisfy({
              (97...122).contains($0) || (48...57).contains($0) || [43, 45, 46].contains($0)
          })
    else { return false }

    return !["javascript", "data", "file", "blob", "vbscript"].contains(scheme)
}

/// Whether `value` is a widget kind or a button id.
public func widgetIdentifierIsAllowed(_ value: String) -> Bool {
    (1...64).contains(value.utf8.count)
        && value.utf8.allSatisfy {
            (48...57).contains($0) || (65...90).contains($0) || (97...122).contains($0)
                || [45, 46, 95].contains($0)
        }
}

private struct WidgetReader {
    private static let maximumNodes = 64
    private static let maximumDepth = 8
    private static let maximumText = 256

    private let bytes: Data
    private var offset: Int
    private var nodes = 0

    init(_ bytes: Data) {
        self.bytes = bytes
        offset = bytes.startIndex
    }

    mutating func u32() throws -> UInt32 {
        guard bytes.endIndex - offset >= 4 else { throw WidgetContentError.malformed }
        defer { offset += 4 }

        return (0..<4).reduce(0) { $0 | UInt32(bytes[offset + $1]) << (8 * UInt32($1)) }
    }

    mutating func count(maximum: Int) throws -> Int {
        let value = Int(try u32())

        guard value <= maximum else { throw WidgetContentError.tooLarge }

        return value
    }

    mutating func choice<T: RawRepresentable>() throws -> T where T.RawValue == UInt32 {
        guard let value = T(rawValue: try u32()) else { throw WidgetContentError.malformed }

        return value
    }

    mutating func flag() throws -> Bool {
        switch try u32() {
        case 0: false
        case 1: true
        default: throw WidgetContentError.malformed
        }
    }

    mutating func text(maximum: Int = WidgetReader.maximumText) throws -> String {
        let length = Int(try u32())

        guard length <= maximum, length <= bytes.endIndex - offset,
              let value = String(data: bytes[offset..<offset + length], encoding: .utf8),
              !value.unicodeScalars.contains(where: {
                  $0.value < 32 || (127...159).contains($0.value)
              })
        else { throw WidgetContentError.malformed }
        offset += length

        return value
    }

    mutating func identifier() throws -> String {
        let value = try text(maximum: 64)

        guard widgetIdentifierIsAllowed(value) else { throw WidgetContentError.malformed }

        return value
    }

    mutating func link() throws -> URL? {
        let value = try text(maximum: 2048)

        if value.isEmpty { return nil }

        guard widgetLinkIsAllowed(value), let link = URL(string: value) else {
            throw WidgetContentError.malformed
        }

        return link
    }

    mutating func paint() throws -> WidgetPaint? {
        guard try flag() else { return nil }
        return WidgetPaint(light: try u32(), dark: try u32())
    }

    mutating func picture() throws -> WidgetPicture {
        let seconds = UInt64(try u32()) | UInt64(try u32()) << 32
        let count = try count(maximum: 7)

        guard count > 0 else { throw WidgetContentError.malformed }
        var layouts: [WidgetSize: WidgetNode] = [:]

        for _ in 0..<count {
            let size: WidgetSize = try choice()
            nodes = 0

            guard layouts.updateValue(try node(depth: 1), forKey: size) == nil else {
                throw WidgetContentError.malformed
            }
        }

        let from = seconds == 0 ? .distantPast : Date(timeIntervalSince1970: Double(seconds))

        return WidgetPicture(from: from, layouts: layouts)
    }

    mutating func node(depth: Int) throws -> WidgetNode {
        nodes += 1

        guard nodes <= Self.maximumNodes, depth <= Self.maximumDepth else {
            throw WidgetContentError.tooLarge
        }

        let tag = try u32()
        let fill = try flag()
        let kind: WidgetNode.Kind

        switch tag {
        case 0, 1:
            let gap = Double(try count(maximum: 32))
            let align: WidgetAlign = try choice()
            let length = try count(maximum: Self.maximumNodes)
            var children: [WidgetNode] = []

            for _ in 0..<length {
                children.append(try node(depth: depth + 1))
            }

            kind = .stack(
                WidgetStack(isRow: tag == 1, gap: gap, align: align, children: children)
            )
        case 2:
            let value = try text()
            let style: WidgetTextStyle = try choice()
            let paint = try paint()
            let lines = Int(try u32())

            guard (1...6).contains(lines) else { throw WidgetContentError.malformed }
            kind = .text(
                WidgetText(
                    value: value, style: style, paint: paint, lines: lines, isPrivate: try flag()
                )
            )
        case 3:
            kind = .symbol(try choice(), try choice(), try paint())
        case 4:
            let permille = try u32()

            guard permille <= 1000 else { throw WidgetContentError.malformed }
            kind = .progress(Double(permille) / 1000, try paint())
        case 5:
            let id = try identifier()
            let label = try text()
            let spoken = try text()
            let icon = try u32()
            let known = icon == 0 ? nil : WidgetIcon(rawValue: icon - 1)

            guard icon == 0 || known != nil, !label.allSatisfy(\.isWhitespace) else {
                throw WidgetContentError.malformed
            }

            let opens = try flag()
            let link = try link()

            guard opens || link == nil else { throw WidgetContentError.malformed }
            kind = .button(
                WidgetButton(
                    id: id, label: label, spoken: spoken, icon: known, opens: opens, link: link,
                    ink: try paint(), surface: try paint(), edge: try paint()
                )
            )
        case 6 where fill:
            kind = .spacer
        default:
            throw WidgetContentError.malformed
        }

        return WidgetNode(kind: kind, fill: fill)
    }

    func finish() throws {
        guard offset == bytes.endIndex else { throw WidgetContentError.malformed }
    }
}
