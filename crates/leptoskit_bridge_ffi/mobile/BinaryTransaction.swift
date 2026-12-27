import CoreGraphics
import Foundation
import LeptosKitBridge

/// Reads `lk_app_render_binary`'s transaction into the `Transaction` the JSON form decodes to.
///
/// `JSONDecoder` took 30 ms to decode the 6,000 mutations that create 1,000 cards; this reads them with
/// fixed-width loads. The layout is documented in the Rust bridge's `binary` module: typed fields for the
/// properties every view uses, and the JSON form for any other property that is set.
extension Transaction {
    init(binary bytes: UnsafeRawBufferPointer) throws {
        var reader = BinaryReader(bytes)
        guard try reader.take(4).elementsEqual("LKB1".utf8) else { throw reader.malformed }
        let root = try reader.int64()
        let count = try reader.uint32()
        var mutations: [Change] = []
        mutations.reserveCapacity(Int(count))

        for _ in 0..<count {
            mutations.append(try reader.change())
        }

        guard reader.atEnd else { throw reader.malformed }
        self.init(version: 1, root: root < 0 ? nil : Int(root), mutations: mutations)
    }
}

private extension Change {
    /// A change carrying one mutation.
    static func with(
        create: Widget? = nil, updateProps: Widget? = nil, updateLayout: WidgetLayout? = nil,
        insertChild: Edge? = nil, removeChild: Edge? = nil, delete: Removed? = nil
    ) -> Change {
        Change(
            create: create, updateProps: updateProps, updateLayout: updateLayout,
            insertChild: insertChild, removeChild: removeChild, delete: delete)
    }
}

/// The properties sent in the JSON form, decoded as the JSON transaction decodes them.
private struct WidgetExtras: Decodable {
    let id: String?
    let autocomplete: String?
    let checked: Bool?
    let slider: WidgetSlider?
    let progress: WidgetProgress?
    let running: Bool?
    let focused: Bool?
    let focusRequest: UInt64?
    let drawing: VectorDrawing?
    let aria: WidgetAria?
    let scrollOffset: ScrollOffset?
    let scene3d: UInt32?
    let video: UInt32?
    let camera: UInt32?
    let map: UInt32?
    let livePhoto: UInt32?
    let italic: Bool?
    let fontFamily: WidgetFontFamily?
    let lineHeight: WidgetLineHeight?
    let direction: String?
    let borderWidths: WidgetBorderWidths?
    let spans: [WidgetTextSpan]?
    let selectOptions: [WidgetSelectOption]?
    let keyboard: String?
    let readOnly: Bool?
    let maxLength: Int?
    let capitalize: String?
    let autocorrect: Bool?
    let submitLabel: String?
    let overlay: WidgetOverlay?
    let appearance: String?
    let tooltip: String?
    let tracksHover: String?
    let tracksContextMenu: Bool?
    let extra: WidgetExtraProps?
}

/// The properties decoded from the `EXT` bitmask (bit 30), before JSON extras.
private struct BinaryExtProps {
    var focusRequest: UInt64?
    var overlay: WidgetOverlay?
    var slider: WidgetSlider?
    var progress: WidgetProgress?
    var readOnly: Bool?
    var maxLength: Int?
    var autocorrect: Bool?
    var autocomplete: String?
    var keyboard: String?
    var capitalize: String?
    var submitLabel: String?
    var aria: WidgetAria?
    var contentInsets: WidgetInsets?
}

/// A cursor over one binary transaction; every read checks it stays in bounds.
private struct BinaryReader {
    /// In wire order: the four first weights, then the ones added after them.
    private static let fontWeights = [
        "regular", "medium", "semibold", "bold", "thin", "extra_light", "light", "extra_bold", "black"
    ]
    private static let textAligns = ["start", "center", "end"]
    private static let directions = ["Ltr", "Rtl"]
    private static let placements = [
        "below_start", "below", "below_end", "above_start", "above", "above_end"
    ]
    private static let keyboards = [
        "text", "email", "number", "decimal", "phone", "url", "search", "date", "time", "date_time"
    ]
    private static let capitalizes = ["none", "words", "sentences", "characters"]
    private static let submitLabels = ["done", "go", "next", "search", "send"]
    private static let ariaLives = ["off", "polite", "assertive"]
    private static let ariaTristates = ["false", "true", "mixed"]
    private static let ariaInvalids = ["false", "true", "grammar", "spelling"]
    private static let ariaCurrents = ["false", "true", "page", "step", "location", "date", "time"]
    private let bytes: UnsafeRawBufferPointer
    private var offset = 0
    var atEnd: Bool { offset == bytes.count }
    var malformed: NativeAppError { NativeAppError(message: "Malformed render transaction at byte \(offset)") }

    init(_ bytes: UnsafeRawBufferPointer) { self.bytes = bytes }

    mutating func take(_ count: Int) throws -> UnsafeRawBufferPointer {
        guard count >= 0, count <= bytes.count - offset else { throw malformed }
        defer { offset += count }

        return UnsafeRawBufferPointer(rebasing: bytes[offset..<offset + count])
    }

    mutating func uint8() throws -> UInt8 { try take(1)[0] }

    mutating func uint16() throws -> UInt16 {
        UInt16(littleEndian: try take(2).loadUnaligned(as: UInt16.self))
    }

    mutating func uint32() throws -> UInt32 {
        UInt32(littleEndian: try take(4).loadUnaligned(as: UInt32.self))
    }

    mutating func int32() throws -> Int32 {
        Int32(littleEndian: try take(4).loadUnaligned(as: Int32.self))
    }

    mutating func uint64() throws -> UInt64 {
        UInt64(littleEndian: try take(8).loadUnaligned(as: UInt64.self))
    }

    mutating func int64() throws -> Int64 {
        Int64(littleEndian: try take(8).loadUnaligned(as: Int64.self))
    }

    mutating func id() throws -> Int { Int(try uint32()) }

    mutating func float() throws -> CGFloat { CGFloat(Float(bitPattern: try uint32())) }

    mutating func double() throws -> Double { Double(bitPattern: try uint64()) }

    mutating func str8() throws -> String { try utf8(take(Int(try uint8()))) }

    mutating func string() throws -> String { try utf8(take(Int(try uint32()))) }

    private func utf8(_ bytes: UnsafeRawBufferPointer) throws -> String {
        guard let text = String(bytes: bytes, encoding: .utf8) else { throw malformed }

        return text
    }

    mutating func change() throws -> Change {
        switch try uint8() {
        case 1:
            let id = try id()
            let kind = try str8()
            let widget = Change.Widget(id: id, kind: kind, props: try props())

            return .with(create: widget)
        case 2:
            let widget = Change.Widget(id: try id(), kind: nil, props: try props())

            return .with(updateProps: widget)
        case 3:
            let layout = WidgetLayout(
                id: try id(), offsetX: try float(), offsetY: try float(), width: try float(), height: try float())

            return .with(updateLayout: layout)
        case 4:
            let edge = Change.Edge(parent: try id(), child: try id(), index: try id())

            return .with(insertChild: edge)
        case 5:
            let edge = Change.Edge(parent: try id(), child: try id(), index: nil)

            return .with(removeChild: edge)
        case 6:
            let removed = Change.Removed(id: try id())

            return .with(delete: removed)
        default:
            throw malformed
        }
    }

    mutating func props() throws -> WidgetProps {
        let present = try uint32()
        func has(_ bit: UInt32) -> Bool { present & (1 << bit) != 0 }

        let text = has(0) ? try string() : nil
        let source = has(1) ? try string() : nil
        let placeholder = has(2) ? try string() : nil
        let value = has(3) ? try string() : nil
        let accessibilityLabel = has(4) ? try string() : nil
        let color = has(5) ? try uint32() : nil
        let background = has(6) ? try uint32() : nil
        let borderColor = has(7) ? try uint32() : nil

        let enabled = has(8) ? try uint8() != 0 : nil
        let hidden = has(9) ? try uint8() != 0 : nil
        let clip = has(10) ? try uint8() != 0 : nil
        let cornerRadius = has(11) ? try float() : nil
        let borderWidth = has(12) ? try float() : nil
        let opacity = has(13) ? try float() : nil
        let fontSize = has(14) ? try float() : nil
        let fontWeight = has(15) ? try choice(Self.fontWeights) : nil

        let textAlign = has(16) ? try choice(Self.textAligns) : nil
        let transform = has(17) ? try self.transform() : nil
        let animation = has(18) ? try self.animation() : nil
        let direction = has(19) ? try choice(Self.directions) : nil
        let italic = has(20) ? try uint8() != 0 : nil
        let lineHeight = has(21) ? try self.lineHeight() : nil
        let fontFamily = has(22) ? try self.fontFamily() : nil
        let checked = has(23) ? try uint8() != 0 : nil
        let running = has(24) ? try uint8() != 0 : nil
        let borderWidths = has(25) ? try self.borderWidths() : nil
        let spans = has(26) ? try self.spans() : nil
        let widgetId = has(27) ? try string() : nil
        let scrollOffset = has(28) ? try self.scrollOffset() : nil
        let focused = has(29) ? try uint8() != 0 : nil
        let ext = has(30) ? try self.extProps() : nil
        let extras = has(31) ? try extras() : nil

        return WidgetProps(
            id: widgetId ?? extras?.id, text: text, source: source, placeholder: placeholder,
            autocomplete: ext?.autocomplete ?? extras?.autocomplete, value: value,
            checked: checked ?? extras?.checked, slider: ext?.slider ?? extras?.slider,
            progress: ext?.progress ?? extras?.progress, running: running ?? extras?.running,
            focused: focused ?? extras?.focused, focusRequest: ext?.focusRequest ?? extras?.focusRequest,
            accessibilityLabel: accessibilityLabel, color: color, background: background,
            enabled: enabled, hidden: hidden, clip: clip, cornerRadius: cornerRadius,
            borderWidth: borderWidth, borderWidths: borderWidths ?? extras?.borderWidths,
            contentInsets: ext?.contentInsets, borderColor: borderColor, opacity: opacity,
            fontSize: fontSize, fontWeight: fontWeight,
            italic: italic ?? extras?.italic, fontFamily: fontFamily ?? extras?.fontFamily,
            lineHeight: lineHeight ?? extras?.lineHeight, textAlign: textAlign,
            direction: direction ?? extras?.direction, spans: spans ?? extras?.spans,
            selectOptions: extras?.selectOptions, drawing: extras?.drawing, aria: ext?.aria ?? extras?.aria,
            scrollOffset: scrollOffset ?? extras?.scrollOffset, transform: transform, animation: animation,
            scene3d: extras?.scene3d, video: extras?.video, camera: extras?.camera, map: extras?.map,
            livePhoto: extras?.livePhoto, keyboard: ext?.keyboard ?? extras?.keyboard,
            readOnly: ext?.readOnly ?? extras?.readOnly, maxLength: ext?.maxLength ?? extras?.maxLength,
            capitalize: ext?.capitalize ?? extras?.capitalize,
            autocorrect: ext?.autocorrect ?? extras?.autocorrect,
            submitLabel: ext?.submitLabel ?? extras?.submitLabel, overlay: ext?.overlay ?? extras?.overlay,
            appearance: extras?.appearance,
            tooltip: extras?.tooltip, tracksHover: extras?.tracksHover,
            tracksContextMenu: extras?.tracksContextMenu, extra: extras?.extra)
    }

    private mutating func scrollOffset() throws -> ScrollOffset {
        let offsetX = try float()
        let offsetY = try float()
        let animated: Bool? = try uint8() != 0 ? true : nil

        return ScrollOffset(offsetX: offsetX, offsetY: offsetY, animated: animated)
    }

    private mutating func extProps() throws -> BinaryExtProps {
        let ext = try uint32()
        func has(_ bit: UInt32) -> Bool { ext & (1 << bit) != 0 }
        var props = BinaryExtProps()

        if has(0) { props.focusRequest = try uint64() }
        if has(1) { props.overlay = try overlay() }
        if has(2) { props.slider = try slider() }
        if has(3) { props.progress = try progress() }
        if has(4) { props.readOnly = try uint8() != 0 }
        if has(5) { props.maxLength = Int(try uint32()) }
        if has(6) { props.autocorrect = try uint8() != 0 }
        if has(7) { props.autocomplete = try string() }
        if has(8) { props.keyboard = try choice(Self.keyboards) }
        if has(9) { props.capitalize = try choice(Self.capitalizes) }
        if has(10) { props.submitLabel = try choice(Self.submitLabels) }
        if has(11) { props.aria = try aria() }
        if has(12) { props.contentInsets = try contentInsets() }

        return props
    }

    private mutating func contentInsets() throws -> WidgetInsets {
        let top = try float()
        let right = try float()
        let bottom = try float()
        let left = try float()

        return WidgetInsets(top: top, right: right, bottom: bottom, left: left)
    }

    private mutating func overlay() throws -> WidgetOverlay {
        let open = try uint8() != 0
        let flags = try uint8()
        let anchor = flags & 1 != 0 ? try string() : nil
        let placement = flags & 2 != 0 ? try choice(Self.placements) : nil
        let initialFocus = flags & 4 != 0 ? try string() : nil

        return WidgetOverlay(open: open, anchor: anchor, placement: placement, initialFocus: initialFocus)
    }

    private mutating func slider() throws -> WidgetSlider {
        let min = try double()
        let max = try double()
        let value = try double()
        let step = try uint8() != 0 ? try double() : nil

        return WidgetSlider(min: min, max: max, value: value, step: step)
    }

    private mutating func progress() throws -> WidgetProgress {
        switch try uint8() {
        case 0: return .indeterminate
        case 1: return .determinate(Float(try double()))
        default: throw malformed
        }
    }

    private mutating func aria() throws -> WidgetAria {
        let mask = try uint32()
        func has(_ bit: UInt32) -> Bool { mask & (1 << bit) != 0 }

        let role = has(0) ? try str8() : nil
        let ariaLevel = has(1) ? try uint32() : nil
        let ariaHidden = has(2) ? try uint8() != 0 : nil
        let ariaLive = has(3) ? try choice(Self.ariaLives) : nil
        let ariaLiveText = has(4) ? try string() : nil
        let ariaExpanded = has(5) ? try uint8() != 0 : nil
        let ariaSelected = has(6) ? try uint8() != 0 : nil
        let ariaChecked = has(7) ? try choice(Self.ariaTristates) : nil
        let ariaPressed = has(8) ? try choice(Self.ariaTristates) : nil
        let ariaBusy = has(9) ? try uint8() != 0 : nil
        let ariaInvalid = has(10) ? try choice(Self.ariaInvalids) : nil
        let ariaRequired = has(11) ? try uint8() != 0 : nil
        let ariaReadOnly = has(12) ? try uint8() != 0 : nil
        let ariaModal = has(13) ? try uint8() != 0 : nil
        let ariaCurrent = has(14) ? try choice(Self.ariaCurrents) : nil
        let ariaPosInSet = has(15) ? try uint32() : nil
        let ariaSetSize = has(16) ? try uint32() : nil
        let ariaDescription = has(17) ? try string() : nil
        let ariaRoleDescription = has(18) ? try string() : nil
        let ariaValueText = has(19) ? try string() : nil
        let tabIndex = has(20) ? try int32() : nil

        return WidgetAria(
            role: role, ariaLevel: ariaLevel, ariaHidden: ariaHidden, ariaLive: ariaLive,
            ariaLiveText: ariaLiveText, ariaExpanded: ariaExpanded, ariaSelected: ariaSelected,
            ariaChecked: ariaChecked, ariaPressed: ariaPressed, ariaBusy: ariaBusy,
            ariaInvalid: ariaInvalid, ariaRequired: ariaRequired, ariaReadOnly: ariaReadOnly,
            ariaModal: ariaModal, ariaCurrent: ariaCurrent, ariaPosInSet: ariaPosInSet,
            ariaSetSize: ariaSetSize, ariaDescription: ariaDescription,
            ariaRoleDescription: ariaRoleDescription, ariaValueText: ariaValueText,
            valueText: nil, tabIndex: tabIndex)
    }

    private mutating func lineHeight() throws -> WidgetLineHeight {
        switch try uint8() {
        case 0: return WidgetLineHeight(relative: try float(), fixed: nil)
        case 1: return WidgetLineHeight(relative: nil, fixed: try float())
        default: throw malformed
        }
    }

    private mutating func fontFamily() throws -> WidgetFontFamily {
        switch try uint8() {
        case 0: return .system
        case 1: return .declared(try uint32())
        default: throw malformed
        }
    }

    private mutating func borderWidths() throws -> WidgetBorderWidths {
        WidgetBorderWidths(top: try float(), right: try float(), bottom: try float(), left: try float())
    }

    private mutating func spans() throws -> [WidgetTextSpan] {
        let count = Int(try uint16())
        var list: [WidgetTextSpan] = []
        list.reserveCapacity(min(count, (bytes.count - offset) / 5))

        for _ in 0..<count {
            let text = try string()
            let flags = try uint8()
            let color = flags & 1 != 0 ? try uint32() : nil
            let background = flags & 2 != 0 ? try uint32() : nil
            let fontWeight = flags & 4 != 0 ? try choice(Self.fontWeights) : nil
            let italic = flags & 8 != 0 ? try uint8() != 0 : nil
            list.append(WidgetTextSpan(
                text: text, color: color, background: background, fontWeight: fontWeight, italic: italic))
        }

        return list
    }

    private mutating func transform() throws -> WidgetTransform {
        WidgetTransform(
            translateX: WidgetOffset(points: try float(), percent: try float()),
            translateY: WidgetOffset(points: try float(), percent: try float()),
            scaleX: try float(), scaleY: try float(), rotate: try float())
    }

    private mutating func animation() throws -> WidgetAnimation {
        let parts = try uint8()
        func has(_ bit: UInt8) -> Bool { parts & (1 << bit) != 0 }

        return WidgetAnimation(
            transition: has(0) ? try transition() : nil, keyframes: has(1) ? try keyframes() : nil,
            entering: has(2) ? try presence() : nil, exiting: has(3) ? try presence() : nil,
            layout: has(4) ? try curve() : nil)
    }

    private mutating func transition() throws -> WidgetTransition {
        let properties = try uint8()
        let delayMs = try float()

        return WidgetTransition(properties: properties, curve: try curve(), delayMs: delayMs)
    }

    private mutating func keyframes() throws -> WidgetKeyframes {
        let durationMs = try float()
        let delayMs = try float()
        let iterations = try float()
        let alternate = try uint8() != 0
        let easing = try self.easing()
        var frames: [WidgetKeyframe] = []

        for _ in 0..<(try uint8()) {
            let offset = try float()
            let visual = try self.visual()
            let easing = try uint8() != 0 ? try self.easing() : nil
            frames.append(WidgetKeyframe(offset: offset, visual: visual, easing: easing))
        }

        return WidgetKeyframes(
            frames: frames, durationMs: durationMs, delayMs: delayMs,
            iterations: iterations.isInfinite ? .infinite : .count(iterations), alternate: alternate, easing: easing)
    }

    private mutating func presence() throws -> WidgetPresence {
        let visual = try self.visual()
        let delayMs = try float()

        return WidgetPresence(visual: visual, curve: try curve(), delayMs: delayMs)
    }

    private mutating func visual() throws -> WidgetVisual {
        let present = try uint8()

        return WidgetVisual(
            opacity: present & 1 != 0 ? try float() : nil, transform: present & 2 != 0 ? try transform() : nil)
    }

    private mutating func curve() throws -> WidgetCurve {
        switch try uint8() {
        case 0: return .timing(durationMs: try float(), easing: try easing())
        case 1: return .spring(mass: try float(), stiffness: try float(), damping: try float())
        default: throw malformed
        }
    }

    private mutating func easing() throws -> WidgetEasing {
        switch try uint8() {
        case 0: return .linear
        case 1: return .cubicBezier(try float(), try float(), try float(), try float())
        default: throw malformed
        }
    }

    private mutating func choice(_ names: [String]) throws -> String {
        let index = Int(try uint8())

        guard index < names.count else { throw malformed }

        return names[index]
    }

    private mutating func extras() throws -> WidgetExtras {
        let json = try take(Int(try uint32()))
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase

        return try decoder.decode(WidgetExtras.self, from: Data(json))
    }
}
