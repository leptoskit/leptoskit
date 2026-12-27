#if os(macOS)
    import AppKit
    @testable import LeptosKitBridge
    @testable import LeptosKitDocumentPicker
    import XCTest

    final class DocumentDropTests: XCTestCase {
        @MainActor
        func testWindowDropDeliversTheOrderedFilesAndBoundedBytes() async throws {
            let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
            defer { try? FileManager.default.removeItem(at: directory) }

            let csv = directory.appendingPathComponent("statement.csv")
            let note = directory.appendingPathComponent("note.txt")
            try Data("a,b".utf8).write(to: csv)
            try Data("hello".utf8).write(to: note)

            let pasteboard = NSPasteboard.withUniqueName()
            defer { pasteboard.releaseGlobally() }

            let drops = DocumentDrops()
            let view = NativeFileDropView()
            view.fileDragHandler = { drops.receive($0) }
            XCTAssertEqual(view.registeredDraggedTypes, [.fileURL])

            XCTAssertTrue(pasteboard.setString("not a file", forType: .string))
            XCTAssertEqual(view.enter(pasteboard, allowsCopy: true), [])
            XCTAssertFalse(view.drop(pasteboard))

            pasteboard.clearContents()
            XCTAssertTrue(pasteboard.writeObjects([csv as NSURL, note as NSURL]))
            view.acceptsFileDrop = false
            XCTAssertEqual(view.enter(pasteboard, allowsCopy: true), [])
            XCTAssertFalse(view.drop(pasteboard))
            let refusedEnter = try await drops.next()
            let refusedLeave = try await drops.next()
            XCTAssertEqual(word(refusedEnter, 0), 0)

            XCTAssertEqual(word(refusedLeave, 0), 1)

            view.acceptsFileDrop = true
            XCTAssertEqual(view.enter(pasteboard, allowsCopy: true), .copy)
            let entered = try await drops.next()
            XCTAssertEqual(word(entered, 0), 0)
            XCTAssertEqual(word(entered, 4), 2)
            XCTAssertNotNil(entered.range(of: Data("text/csv".utf8)))
            XCTAssertTrue(view.drop(pasteboard))

            let dropped = try await drops.next()
            XCTAssertEqual(word(dropped, 0), 2)
            XCTAssertEqual(word(dropped, 8), 2)
            let batch = word(dropped, 4)
            let csvReply = try await drops.read(batch: batch, index: 0, limit: 3)
            let noteReply = try await drops.read(batch: batch, index: 1, limit: 5)
            XCTAssertEqual(csvReply.suffix(3), Data("a,b".utf8))
            XCTAssertEqual(noteReply.suffix(5), Data("hello".utf8))

            do {
                _ = try await drops.read(batch: batch, index: 0, limit: 2)
                XCTFail("The app's byte limit was ignored")
            } catch let error as PluginError {
                XCTAssertEqual(error, .tooLarge)
            }

            XCTAssertEqual(view.enter(pasteboard, allowsCopy: true), .copy)
            XCTAssertTrue(view.drop(pasteboard))
            do {
                _ = try await drops.read(batch: batch, index: 0, limit: 3)
                XCTFail("The old drop handle still worked")
            } catch let error as PluginError {
                XCTAssertEqual(error, .unavailable)
            }
        }

        private func word(_ data: Data, _ offset: Int) -> UInt32 {
            data.withUnsafeBytes {
                UInt32(littleEndian: $0.loadUnaligned(fromByteOffset: offset, as: UInt32.self))
            }
        }
    }
#endif
