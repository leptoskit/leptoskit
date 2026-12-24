import CLeptosKitBridge
import Foundation
import LeptosKitBridge
import Testing

@testable import LeptosKitAccessibility

/// Allocate a payload through the real C ABI; its bytes outlive the bridge.
@MainActor
private func payload(_ data: Data = Data()) throws -> NativeBuffer {
    let bridge = try #require(lk_bridge_create())
    defer { lk_bridge_destroy(bridge) }
    let name = Array("accessibility".utf8)
    let methods: [UInt32] = [0]
    let plugin = name.withUnsafeBufferPointer { name in
        methods.withUnsafeBufferPointer { methods in
            lk_bridge_register(bridge, name.baseAddress, name.count, methods.baseAddress, methods.count)
        }
    }
    #expect(plugin == 0)
    #expect(lk_bridge_grant(bridge, 0, 0, true) == 0)
    let call = data.withUnsafeBytes {
        lk_bridge_submit(bridge, 0, 0, $0.baseAddress?.assumingMemoryBound(to: UInt8.self), $0.count)
    }
    #expect(call > 0)
    var request = lk_request()
    #expect(lk_bridge_next_request(bridge, &request) == 1)

    return NativeBuffer(taking: request.payload)
}

private func announcement(_ urgency: UInt8, _ text: [UInt8]) -> Data {
    Data([urgency, 0, 0, 0, UInt8(text.count), 0, 0, 0] + text)
}

@Test
func settingsMatchTheRustCratesBytes() {
    let settings = AccessibilitySettings(
        screenReader: true, reduceMotion: false, boldText: nil, increaseContrast: true, reduceTransparency: false,
        textScale: 1.5)
    let bytes = Data([2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0xc0, 0x3f])
    #expect(settings.encoded() == bytes)
    #expect(bytes.isSettings)
    #expect(AccessibilitySettings().encoded() == Data(count: 24))
    #expect(Data(count: 24).isSettings)

    #expect(!bytes.dropLast().isSettings)
    #expect(!(bytes + [0]).isSettings)
    var unknown = bytes
    unknown[4] = 3
    #expect(!unknown.isSettings)
    var negative = bytes
    negative[23] = 0xbf
    #expect(!negative.isSettings)
}

@Test
func announcementsRefuseWhatRustRefuses() throws {
    let ending = try Announcement(announcement(1, Array("Hi".utf8)))
    #expect(ending.text == "Hi")
    #expect(ending.isAssertive)
    #expect(try !Announcement(announcement(0, Array("Gespeichert ✓".utf8))).isAssertive)

    let invalid = [
        Data(), announcement(0, []), announcement(0, [0x20, 0x0a]), announcement(2, [0x48]), announcement(0, [0xff]),
        announcement(0, [0x48]) + [0], announcement(0, [0x48, 0x69]).dropLast()
    ]

    for bytes in invalid {
        #expect(throws: PluginError.invalidArgument) { try Announcement(Data(bytes)) }
    }

    let long = Data([0, 0, 0, 0, 1, 0x10, 0, 0]) + Data(repeating: 0x61, count: 4097)
    #expect(throws: PluginError.tooLarge) { try Announcement(long) }
}

@Test
@MainActor
func aSnapshotIsWhatTheSystemSaysAndCloseIsTerminal() async throws {
    let plugin = AccessibilityPlugin()
    let snapshot = try await plugin.invoke(method: 0, payload: payload())
    #expect(snapshot == AccessibilitySettings.current.encoded())
    #expect(snapshot.isSettings)
    #expect(snapshot.field(0) != 0)
    #expect(snapshot.field(1) != 0)

    let hello = announcement(0, Array("Hello".utf8))
    #expect(try await plugin.invoke(method: 2, payload: payload(hello)).isEmpty)

    await #expect(throws: PluginError.invalidArgument) {
        try await plugin.invoke(method: 0, payload: payload(Data([0])))
    }
    await #expect(throws: PluginError.invalidArgument) {
        try await plugin.invoke(method: 1, payload: payload(Data(count: 23)))
    }
    await #expect(throws: PluginError.unavailable) {
        try await plugin.invoke(method: 3, payload: payload())
    }

    plugin.close()
    plugin.close()
    await #expect(throws: PluginError.cancelled) {
        try await plugin.invoke(method: 0, payload: payload())
    }
}

@Test
@MainActor
func aWaitAnswersDifferentSettingsAtOnceAndEndsWithItsCaller() async throws {
    let plugin = AccessibilityPlugin()
    defer { plugin.close() }
    let current = try await plugin.invoke(method: 0, payload: payload())
    // A caller that knew nothing hears the current settings at once.
    #expect(try await plugin.invoke(method: 1, payload: payload(Data(count: 24))) == current)

    for _ in 0..<2 {
        let pending = Task { @MainActor in try await plugin.invoke(method: 1, payload: payload(current)) }
        try await Task.sleep(for: .milliseconds(10))
        await #expect(throws: PluginError.busy) {
            try await plugin.invoke(method: 1, payload: payload(current))
        }
        pending.cancel()
        await #expect(throws: CancellationError.self) { try await pending.value }
    }

    let pending = Task { @MainActor in try await plugin.invoke(method: 1, payload: payload(current)) }
    try await Task.sleep(for: .milliseconds(10))
    plugin.close()
    await #expect(throws: PluginError.cancelled) { try await pending.value }
}
