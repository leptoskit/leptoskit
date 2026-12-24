import Darwin
import Foundation
import LeptosKitBridge

/// Follows a development guest, and on iOS reads one QR code. A Mac has the
/// address in its terminal, so `scan` stays unavailable there.
@MainActor
public final class DevClientPlugin: NativePlugin {
    public let name = "dev-client"
    public let methods: [UInt32] = [0, 1, 2]
    private var closed = false
    #if os(iOS)
    private let scanner: DevClientScanner
    #endif

    public init(context: NativePluginContext) {
        #if os(iOS)
        scanner = DevClientScanner(context: context)
        #endif
    }

    public func invoke(method: UInt32, payload: NativeBuffer) async throws -> Data {
        guard !closed else { throw PluginError.cancelled }
        switch method {
        case 0:
            guard payload.count == 0 else { throw PluginError.invalidArgument }
            return status(1)
        case 1:
            let url = try DevClientWire.canonical(payload)
            let followed = DevelopmentSession.follow?(url) ?? false
            guard followed else { throw PluginError.unavailable }
            return Data()
        case 2:
            guard payload.count == 0 else { throw PluginError.invalidArgument }
            #if os(iOS)
            return try await DevClientWire.encode(scanner.scan())
            #else
            throw PluginError.unavailable
            #endif
        default:
            throw PluginError.unavailable
        }
    }

    public func close() {
        closed = true
        #if os(iOS)
        scanner.cancel()
        #endif
    }

    private func status(_ value: UInt32) -> Data {
        var little = value.littleEndian
        return Data(bytes: &little, count: 4)
    }
}

enum DevClientWire {
    static func encode(_ text: String) -> Data {
        let body = Data(text.utf8)
        var length = UInt32(body.count).littleEndian

        return Data(bytes: &length, count: 4) + body
    }

    static func canonical(_ payload: NativeBuffer) throws -> String {
        let text = try text(payload)
        if let android = one(text, platform: "android") { return android }
        if let ios = one(text, platform: "ios") { return ios }
        throw PluginError.invalidArgument
    }

    /// The guest that a link to the app names: `leptoskit://open?url=` and the
    /// address, percent-encoded.
    static func linked(_ link: String) -> String? {
        let start = "leptoskit://open?url="
        guard link.lowercased().hasPrefix(start) else { return nil }
        let named = link.dropFirst(start.count)
        guard !named.contains("&"), let address = String(named).removingPercentEncoding else { return nil }
        return one(address, platform: "ios")
    }

    static func text(_ payload: NativeBuffer) throws -> String {
        try payload.withUnsafeBytes { raw in
            guard raw.count >= 4 else { throw PluginError.invalidArgument }
            let length = Int(UInt32(littleEndian: raw.loadUnaligned(as: UInt32.self)))
            guard raw.count == 4 + length else { throw PluginError.invalidArgument }
            let body = UnsafeRawBufferPointer(rebasing: raw.dropFirst(4))
            guard let text = String(bytes: body, encoding: .utf8) else { throw PluginError.invalidArgument }
            return text
        }
    }

    private static func one(_ scanned: String, platform: String) -> String? {
        let text = scanned.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !text.contains("?"), !text.contains("#") else { return nil }
        guard text.unicodeScalars.allSatisfy({ !CharacterSet.whitespacesAndNewlines.contains($0) }) else {
            return nil
        }
        let scheme: String
        let rest: Substring
        if text.hasPrefix("http://") {
            scheme = "http"
            rest = text.dropFirst(7)
        } else if text.hasPrefix("https://") {
            scheme = "https"
            rest = text.dropFirst(8)
        } else {
            return nil
        }
        guard !rest.contains("@") else { return nil }
        let authority: Substring
        var path: String
        if let slash = rest.firstIndex(of: "/") {
            authority = rest[..<slash]
            path = String(rest[slash...])
        } else {
            authority = rest
            path = ""
        }
        while path.count > 1, path.hasSuffix("/") { path.removeLast() }
        if path == "/" { path = "" }
        guard let (host, port) = split(String(authority), scheme: scheme) else { return nil }
        // The session token gates everything, so the address names no
        // development guest without it.
        let guestPrefix = "/_leptoskit/dev/"
        guard path.hasPrefix(guestPrefix) else { return nil }
        let segments = path.dropFirst(guestPrefix.count)
            .split(separator: "/", omittingEmptySubsequences: false)
        guard let token = segments.first, !token.isEmpty else { return nil }
        let guest = "/_leptoskit/dev/\(token)/\(platform)/guest"
        if segments.count == 1 { return "\(scheme)://\(host):\(port)\(guest)" }
        guard segments.count == 3, segments[1] == platform, segments[2] == "guest" else {
            return nil
        }
        return "\(scheme)://\(host):\(port)\(guest)"
    }

    private static func split(_ authority: String, scheme: String) -> (String, Int)? {
        guard !authority.isEmpty else { return nil }
        let host: String
        let explicit: Int?
        if authority.hasPrefix("[") {
            guard let end = authority.firstIndex(of: "]") else { return nil }
            host = String(authority[authority.index(after: authority.startIndex)..<end])
            let after = authority[authority.index(after: end)...]
            if after.isEmpty {
                explicit = nil
            } else if after.hasPrefix(":") {
                guard let value = port(String(after.dropFirst())) else { return nil }
                explicit = value
            } else {
                return nil
            }
        } else if let index = authority.lastIndex(of: ":") {
            let name = authority[..<index]
            guard !name.isEmpty, !name.contains(":") else { return nil }
            host = String(name)
            guard let value = port(String(authority[authority.index(after: index)...])) else { return nil }
            explicit = value
        } else {
            host = authority
            explicit = nil
        }
        guard devHost(host) || (scheme == "https" && publicName(host)) else { return nil }
        let rendered = host.contains(":") ? "[\(host)]" : host
        return (rendered, explicit ?? (scheme == "https" ? 443 : 80))
    }

    private static func port(_ text: String) -> Int? {
        guard let value = Int(text), (1...65535).contains(value) else { return nil }
        return value
    }

    private static func isName(_ name: some StringProtocol) -> Bool {
        name.split(separator: ".", omittingEmptySubsequences: false).allSatisfy { label in
            (1...63).contains(label.count) && !label.hasPrefix("-") && !label.hasSuffix("-")
                && label.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-") }
        }
    }

    /// A name on the internet, whose certificate says that it is the one.
    private static func publicName(_ host: String) -> Bool {
        guard let dot = host.lastIndex(of: "."), isName(host),
            let first = host[host.index(after: dot)...].first
        else { return false }
        return first.isASCII && first.isLetter
    }

    private static func devHost(_ host: String) -> Bool {
        if host.lowercased() == "localhost" { return true }
        for suffix in [".local", ".ts.net"] where host.lowercased().hasSuffix(suffix) {
            return isName(host.dropLast(suffix.count))
        }
        var v4 = in_addr()
        if host.withCString({ inet_pton(AF_INET, $0, &v4) }) == 1 {
            let bytes = withUnsafeBytes(of: v4.s_addr) { Array($0) }
            let firstOctet = Int(bytes[0])
            let secondOctet = Int(bytes[1])
            if firstOctet == 0 || firstOctet == 255 || (224...239).contains(firstOctet) { return false }
            return firstOctet == 127 || firstOctet == 10 || (firstOctet == 169 && secondOctet == 254)
                // Shared addresses, which Tailscale gives its devices.
                || (firstOctet == 100 && (64...127).contains(secondOctet))
                || (firstOctet == 172 && (16...31).contains(secondOctet))
                || (firstOctet == 192 && secondOctet == 168)
        }
        var v6 = in6_addr()
        guard host.withCString({ inet_pton(AF_INET6, $0, &v6) }) == 1 else { return false }
        let bytes = withUnsafeBytes(of: v6) { Array($0) }
        let first = Int(bytes[0])
        let second = Int(bytes[1])
        let unspecified = bytes.allSatisfy { $0 == 0 }
        let loopback = bytes.dropLast().allSatisfy { $0 == 0 } && bytes.last == 1
        return !unspecified && (loopback || first & 0xfe == 0xfc || (first == 0xfe && second & 0xc0 == 0x80))
    }
}
