import CLeptosKitBridge
import Foundation
import LeptosKitBridge
@testable import LeptosKitHomeWidgets
@testable import LeptosKitWidgetContent
import Testing

@MainActor
private final class HomeWidgetSpy: HomeWidgetService {
    var sharedStoreReady = true
    var writes: [(String, Data)] = []
    var removed: [String] = []
    var reloads: [String?] = []
    var controlReloads: [String?] = []
    var published: [String: Data] = [:]
    var presses: [WidgetStore.Press] = []
    private var store: [String: Data] = [:]

    func publish(_ content: Data, kind: String) { published[kind] = content }

    func unpublish(kind: String) { published.removeValue(forKey: kind) }

    func nextPress() async throws -> WidgetStore.Press {
        guard !presses.isEmpty else { throw PluginError.unavailable }

        return presses.removeFirst()
    }

    func write(kind: String, bytes: Data) {
        writes.append((kind, bytes))
        store[kind] = bytes
    }

    func read(kind: String) -> Data? { store[kind] }

    func remove(kind: String) {
        removed.append(kind)
        store.removeValue(forKey: kind)
    }

    func kinds() -> [String] { Array(store.keys) }

    func reload(kind: String?) {
        reloads.append(kind)
    }

    func reloadControls(kind: String?) {
        controlReloads.append(kind)
    }
}

private func payload(_ bytes: [UInt8] = []) throws -> NativeBuffer {
    let bridge = try #require(lk_bridge_create())
    defer { lk_bridge_destroy(bridge) }
    let name = Array("test".utf8)
    let methods: [UInt32] = [0]
    let plugin = name.withUnsafeBufferPointer { name in
        methods.withUnsafeBufferPointer { methods in
            lk_bridge_register(bridge, name.baseAddress, name.count, methods.baseAddress, methods.count)
        }
    }
    #expect(plugin == 0)
    #expect(lk_bridge_grant(bridge, 0, 0, true) == 0)
    let call = bytes.withUnsafeBufferPointer { lk_bridge_submit(bridge, 0, 0, $0.baseAddress, $0.count) }

    #expect(call > 0)
    var request = lk_request()
    #expect(lk_bridge_next_request(bridge, &request) == 1)

    return NativeBuffer(taking: request.payload)
}

private func lengthPrefixed(_ value: String) -> [UInt8] {
    var bytes: [UInt8] = []
    let utf8 = Array(value.utf8)
    let length = UInt32(utf8.count).littleEndian
    withUnsafeBytes(of: length) { bytes.append(contentsOf: $0) }
    bytes.append(contentsOf: utf8)

    return bytes
}

private func appendU32(_ value: UInt32, to bytes: inout [UInt8]) {
    withUnsafeBytes(of: value.littleEndian) { bytes.append(contentsOf: $0) }
}

private func encodeSnapshot(
    kind: String = "status",
    family: UInt32 = 2,
    title: String = "Inbox",
    body: String = "3 unread",
    url: String = "myapp://inbox"
) -> [UInt8] {
    var bytes = lengthPrefixed(kind)
    appendU32(family, to: &bytes)
    bytes += lengthPrefixed(title)
    bytes += lengthPrefixed(body)
    bytes += lengthPrefixed(url)

    return bytes
}

private func encodeControl(
    id: String = "focus_mode",
    title: String = "Focus",
    valueLabel: String = "25m",
    symbolName: String = "timer",
    kindTag: UInt32 = 2,
    actionId: String = "toggle_focus"
) -> [UInt8] {
    var bytes: [UInt8] = []
    appendU32(1, to: &bytes)
    bytes += lengthPrefixed(id)
    bytes += lengthPrefixed(title)
    bytes += lengthPrefixed(valueLabel)
    bytes += lengthPrefixed(symbolName)
    appendU32(kindTag, to: &bytes)
    bytes += lengthPrefixed(actionId)

    return bytes
}

@Test
@MainActor
func capabilitySetGetClearReloadAndClose() async throws {
    let service = HomeWidgetSpy()
    let plugin = HomeWidgetsPlugin(service: service)
    let kindOnly = lengthPrefixed("status")
    let encoded = encodeSnapshot()

    #expect(try await plugin.invoke(method: 0, payload: payload()) == Data([1 | (1 << 1) | (1 << 3), 0, 0, 0]))
    #expect(try await plugin.invoke(method: 1, payload: payload(encoded)) == Data())
    #expect(service.writes.count == 1)
    #expect(service.writes[0].0 == "status")
    #expect(try await plugin.invoke(method: 2, payload: payload(kindOnly)) == Data(encoded))
    #expect(LeptosKitWidgetStore.decodeSnapshot(Data(encoded))?.title == "Inbox")
    #expect(try await plugin.invoke(method: 5, payload: payload(kindOnly)) == Data([0, 0, 0, 0]))
    #expect(try await plugin.invoke(method: 4, payload: payload(kindOnly)) == Data())
    #expect(service.reloads == ["status"])
    #expect(try await plugin.invoke(method: 4, payload: payload()) == Data())
    #expect(service.reloads == ["status", nil])
    #expect(try await plugin.invoke(method: 3, payload: payload(kindOnly)) == Data())
    #expect(service.removed == ["status"])

    plugin.close()
    await #expect(throws: PluginError.cancelled) {
        try await plugin.invoke(method: 0, payload: payload())
    }
}

@Test
@MainActor
func timelineControlCenterAndQuickTileBoundary() async throws {
    let service = HomeWidgetSpy()
    let plugin = HomeWidgetsPlugin(service: service)

    let snapshot = encodeSnapshot(kind: "steps", family: 1, title: "Steps", body: "5,000", url: "")
    var timeline: [UInt8] = []
    appendU32(1, to: &timeline) // version
    appendU32(2, to: &timeline) // LockScreenRectangular
    appendU32(1, to: &timeline) // AfterSeconds
    appendU32(900, to: &timeline)
    appendU32(1, to: &timeline) // 1 entry
    appendU32(1_700_000_000, to: &timeline) // lo

    appendU32(0, to: &timeline) // hi
    appendU32(UInt32(snapshot.count), to: &timeline)
    timeline += snapshot

    #expect(try await plugin.invoke(method: 6, payload: payload(timeline)) == Data())
    #expect(try await plugin.invoke(method: 7, payload: payload(lengthPrefixed("steps"))) == Data(timeline))

    let control = encodeControl()
    #expect(try await plugin.invoke(method: 8, payload: payload(control)) == Data())
    let readControl = try await plugin.invoke(method: 9, payload: payload(lengthPrefixed("focus_mode")))
    #expect(readControl == Data(control))
    #expect(LeptosKitWidgetStore.decodeControl(readControl)?.isOn == true)

    #expect(try await plugin.invoke(method: 10, payload: payload(lengthPrefixed("focus_mode"))) == Data())
    #expect(try await plugin.invoke(method: 10, payload: payload()) == Data())
    #expect(service.controlReloads == ["focus_mode", nil])

    // Android Quick Settings tiles validate then answer Unavailable on Apple.
    await #expect(throws: PluginError.unavailable) {
        try await plugin.invoke(method: 12, payload: payload(lengthPrefixed("quick_capture")))
    }
    plugin.close()
}

@Test
@MainActor
func invalidPayloadsNeverTouchStorage() async throws {
    let service = HomeWidgetSpy()
    let plugin = HomeWidgetsPlugin(service: service)

    await #expect(throws: PluginError.invalidArgument) {
        try await plugin.invoke(method: 0, payload: payload([0]))
    }
    await #expect(throws: PluginError.invalidArgument) {
        try await plugin.invoke(method: 1, payload: payload([0, 0, 0, 1, 0]))
    }
    #expect(service.writes.isEmpty)
    #expect(service.reloads.isEmpty)
    plugin.close()
}

/// `tests/widget.hex`, which the Rust encoder is tested against.
private let widgetHex = """
01000000060000007374617475730b0000006d796170703a2f2f6e6f7701000000ffe8ecff5c2128ff02000000000000
000000000002000000000000000200000000000000090000005265636f7264696e670000000000000000010000000000
000001000000000000000000000009000000000000000300000001000000010000000600000002000000050000000300
000000000000000000000300000001000000331219fffff1f4ff02000000010000000d0000005265636f7264696e6720
e29c93010000000000000001000000000000000600000001000000050000000100000006000000736176652e35050000
0035206d696e170000005361766520746865206c6173742035206d696e75746573050000000000000000000000010000
00331219fffff1f4ff01000000ffe8ecff5c2128ff01000000331219fffff1f4ff0500000000000000040000006f7065
6e040000004f70656e0000000000000000010000000b0000006d796170703a2f2f6e6f77000000000000000000000000
02000000000000000d00000041206c6f6e676572206c696e650000000001000000331219fffff1f4ff03000000010000
000400000000000000a401000001000000331219fffff1f4ff00d2496b00000000010000000000000002000000000000
00120000004e6f742075706461746564206c6174656c7900000000000000000100000000000000
"""

private func widgetFixture() -> Data {
    let digits = Array(widgetHex.filter { !$0.isNewline })
    return Data(stride(from: 0, to: digits.count, by: 2).compactMap {
        UInt8(String(digits[$0...$0 + 1]), radix: 16)
    })
}

@Test
func publishedWidgetsDecodeAsRustWroteThem() throws {
    let bytes = widgetFixture()
    let widget = try WidgetContent(bytes)

    #expect(widget.kind == "status")
    #expect(widget.link == URL(string: "myapp://now"))
    #expect(widget.pictures.count == 2)

    let now = widget.pictures[0]
    let medium = try #require(now.layout(at: .medium))
    #expect(now.layout(at: .small) != medium)
    #expect(now.layout(at: .large) == medium)
    #expect(now.layout(at: .lockInline) == nil)

    guard case let .stack(column) = medium.kind else {
        Issue.record("the medium layout is a column")

        return
    }

    #expect(!column.isRow)
    #expect(column.children.contains { child in
        guard case let .text(text) = child.kind else { return false }
        return text.isPrivate && text.lines == 3
    })
    let buttons = column.children.flatMap { child -> [WidgetButton] in

        guard case let .stack(row) = child.kind else { return [] }
        return row.children.compactMap { child in

            guard case let .button(button) = child.kind else { return nil }
            return button
        }
    }
    #expect(buttons.map(\.id) == ["save.5", "open"])
    #expect(buttons.map { $0.edge != nil } == [true, false])
    #expect(buttons.map(\.opens) == [false, true])

    let later = widget.pictures[1].from
    #expect(widget.pictures(from: later).count == 1)
    #expect(widget.pictures(from: later.addingTimeInterval(-1)).count == 2)

    for length in 0..<bytes.count {
        #expect(throws: WidgetContentError.self) { try WidgetContent(bytes.prefix(length)) }
    }

    #expect(throws: WidgetContentError.self) { try WidgetContent(bytes + [0]) }
}

@Test
func theAppAndItsWidgetsShareOneFolder() throws {
    let folder = FileManager.default.temporaryDirectory
        .appendingPathComponent(UUID().uuidString, isDirectory: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let store = WidgetStore(folder: folder, app: "dev.leptoskit.tests")
    let content = widgetFixture()

    #expect(store.read(kind: "status") == nil)
    #expect(try store.write(content, kind: "status"))
    #expect(try !store.write(content, kind: "status"))
    #expect(store.read(kind: "status") == content)
    try store.remove(kind: "status")
    #expect(store.read(kind: "status") == nil)

    let first = Date(timeIntervalSince1970: 1_000)

    for offset in 0..<WidgetStore.maximumPresses + 2 {
        try store.record(.init(
            kind: "status", button: "save.\(offset)", at: first.addingTimeInterval(Double(offset))
        ))
    }

    // The oldest two made room, and the rest come back in order, once each.
    #expect(store.takePress() == .init(
        kind: "status", button: "save.2", at: first.addingTimeInterval(2)
    ))
    #expect(store.takePress()?.button == "save.3")

    while store.takePress() != nil {}
    #expect(!store.hasPresses)
}

@Test
@MainActor
func publishAndPressCrossTheBridge() async throws {
    let service = HomeWidgetSpy()
    let plugin = HomeWidgetsPlugin(service: service)
    let bytes = widgetFixture()

    #expect(try await plugin.invoke(method: 13, payload: payload(Array(bytes))) == Data())
    #expect(service.published["status"] == bytes)
    #expect(try await plugin.invoke(method: 3, payload: payload(lengthPrefixed("status"))) == Data())
    #expect(service.published.isEmpty)

    service.presses = [.init(kind: "status", button: "save.5", at: Date(timeIntervalSinceNow: -90))]
    let reply = [UInt8](try await plugin.invoke(method: 14, payload: payload()))
    #expect(reply.starts(with: lengthPrefixed("status") + lengthPrefixed("save.5")))
    let age = reply.suffix(4).reversed().reduce(UInt32(0)) { $0 << 8 | UInt32($1) }
    #expect((90...95).contains(age))
}
