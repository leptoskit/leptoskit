import CLeptosKitBridge
import Foundation
@testable import LeptosKitAgeRange
import LeptosKitBridge
import Testing

private func buffer(_ bytes: Data = Data()) throws -> NativeBuffer {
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
	let call = bytes.withUnsafeBytes {
		lk_bridge_submit(bridge, 0, 0, $0.baseAddress?.assumingMemoryBound(to: UInt8.self), $0.count)
	}
	#expect(call > 0)
	var request = lk_request()
	#expect(lk_bridge_next_request(bridge, &request) == 1)

	return NativeBuffer(taking: request.payload)
}

@MainActor
struct AgeRangeTests {
	@Test func capabilityAndThresholdValidateBounds() throws {
		#expect(AgeRangeWire.capability(.unavailable).count == 4)
		#expect(AgeRangeWire.responseUnavailable().count == 4)
		var threshold = Data()
		appendU32(&threshold, 18)
		#expect(try AgeRangeWire.threshold(buffer(threshold)) == 18)
	}

	@Test func rejectsZeroAndOversizeThresholds() async throws {
		var zero = Data()
		appendU32(&zero, 0)
		await #expect(throws: PluginError.invalidArgument) {
			_ = try AgeRangeWire.threshold(buffer(zero))
		}
		var over = Data()
		appendU32(&over, 121)
		await #expect(throws: PluginError.invalidArgument) {
			_ = try AgeRangeWire.threshold(buffer(over))
		}
	}
}

private func appendU32(_ data: inout Data, _ value: UInt32) {
	var little = value.littleEndian
	withUnsafeBytes(of: &little) { data.append(contentsOf: $0) }
}
