@testable import LeptosKitMacControllers
import AppKit
import Testing

@Suite(.serialized)
@MainActor
struct MacStatusPanelTests {
    private static let size = NSSize(width: 360, height: 540)
    /// A 1440 by 900 screen without its 24-point menu bar.
    private static let room = NSRect(x: 0, y: 0, width: 1440, height: 876)

    private func item(at left: CGFloat) -> NSRect {
        NSRect(x: left, y: 876, width: 30, height: 24)
    }

    @Test func hangsCentredUnderItsItem() {
        let frame = MacStatusPanel.frame(size: Self.size, under: item(at: 700), in: Self.room)
        #expect(frame.midX == 715)
        #expect(frame.maxY == 876)
        // Six points of the window are the gap to the menu bar.
        #expect(frame.size == NSSize(width: 360, height: 546))
    }

    @Test func staysInsideTheScreen() {
        let right = MacStatusPanel.frame(size: Self.size, under: item(at: 1400), in: Self.room)
        #expect(right.maxX == 1432)
        let left = MacStatusPanel.frame(size: Self.size, under: item(at: 0), in: Self.room)
        #expect(left.minX == 8)
        // A second screen to the left of the main one has negative coordinates.
        let second = NSRect(x: -1200, y: 100, width: 1200, height: 700)
        let there = MacStatusPanel.frame(
            size: Self.size, under: NSRect(x: -40, y: 800, width: 30, height: 24), in: second)
        #expect(there.maxX == -8)
    }

    @Test func getsShorterOnAShortScreen() {
        let short = NSRect(x: 0, y: 80, width: 1024, height: 400)
        let frame = MacStatusPanel.frame(
            size: Self.size, under: NSRect(x: 500, y: 480, width: 30, height: 24), in: short)
        #expect(frame.minY == 88)
        #expect(frame.maxY == 480)
    }

    @Test func takesTheCornerWithoutAnItem() {
        let frame = MacStatusPanel.frame(size: Self.size, under: nil, in: Self.room)
        #expect(frame.maxX == 1432)
        #expect(frame.maxY == 876)
    }

    /// Content is made once, on the first opening, and again only after it was discarded.
    @Test func makesItsContentOnTheFirstOpening() throws {
        _ = NSApplication.shared
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        defer { NSStatusBar.system.removeStatusItem(item) }
        let button = try #require(item.button)
        var made = 0
        var changes: [Bool] = []
        let panel = MacStatusPanel(size: Self.size) {
            made += 1
            let content = NSViewController()
            content.view = NSView()
            return content
        }
        panel.onOpenChange = { changes.append($0) }
        #expect(made == 0)
        #expect(panel.window == nil)

        panel.toggle(from: button)
        #expect(panel.isOpen)
        let window = try #require(panel.window)
        #expect(window.canBecomeKey)
        #expect(!window.canBecomeMain)
        #expect(window.styleMask.contains(.nonactivatingPanel))
        panel.toggle(from: button)
        #expect(!panel.isOpen)
        panel.toggle(from: button)
        #expect(made == 1)
        #expect(panel.window === window)

        panel.discard()
        #expect(!panel.isOpen)
        #expect(panel.window == nil)
        #expect(changes == [true, false, true, false])
        panel.open(from: button)
        #expect(made == 2)
        panel.discard()
    }

    @Test func staysAwayWithoutContent() throws {
        _ = NSApplication.shared
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        defer { NSStatusBar.system.removeStatusItem(item) }
        let panel = MacStatusPanel(size: Self.size) { nil }
        panel.open(from: try #require(item.button))
        #expect(!panel.isOpen)
        #expect(panel.window == nil)
    }
}
