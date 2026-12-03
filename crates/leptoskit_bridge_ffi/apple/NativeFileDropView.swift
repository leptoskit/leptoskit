#if os(macOS)
    import AppKit

    /// File URLs stay in the native host. A plugin can turn them into guest handles.
    public enum NativeFileDrag {
        case entered([URL])
        case left
        case dropped([URL])
    }

    /// The generated Mac host's flipped content view and window-wide drop target.
    public final class NativeFileDropView: NSView {
        private static let maxFiles = 32
        private var draggingFiles = false

        /// Called for file drags only. For a drop, return whether it was accepted.
        public var fileDragHandler: ((NativeFileDrag) -> Bool)? {
            didSet {
                if fileDragHandler == nil {
                    unregisterDraggedTypes()
                    draggingFiles = false
                } else {
                    registerForDraggedTypes([.fileURL])
                }
            }
        }

        /// Leave may still be reported when the guest rejects the operation.
        public var acceptsFileDrop = true
        public override var isFlipped: Bool { true }

        public override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
            enter(sender.draggingPasteboard, allowsCopy: sender.draggingSourceOperationMask.contains(.copy))
        }

        public override func draggingUpdated(_ sender: any NSDraggingInfo) -> NSDragOperation {
            operation(allowsCopy: sender.draggingSourceOperationMask.contains(.copy))
        }

        public override func draggingExited(_ sender: (any NSDraggingInfo)?) {
            leave()
        }

        public override func draggingEnded(_ sender: any NSDraggingInfo) {
            leave()
        }

        public override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
            drop(sender.draggingPasteboard)
        }

        func enter(_ pasteboard: NSPasteboard, allowsCopy: Bool) -> NSDragOperation {
            guard let handler = fileDragHandler else { return [] }
            let urls = Self.files(in: pasteboard)
            guard !urls.isEmpty else { return [] }

            draggingFiles = true
            _ = handler(.entered(urls))
            return operation(allowsCopy: allowsCopy)
        }

        func leave() {
            guard draggingFiles else { return }

            draggingFiles = false
            _ = fileDragHandler?(.left)
        }

        func drop(_ pasteboard: NSPasteboard) -> Bool {
            guard draggingFiles, acceptsFileDrop else {
                leave()
                return false
            }

            let urls = Self.files(in: pasteboard)
            guard !urls.isEmpty, fileDragHandler?(.dropped(urls)) == true else {
                leave()
                return false
            }

            draggingFiles = false
            return true
        }

        private func operation(allowsCopy: Bool) -> NSDragOperation {
            draggingFiles && acceptsFileDrop && allowsCopy ? .copy : []
        }

        private static func files(in pasteboard: NSPasteboard) -> [URL] {
            guard let items = pasteboard.pasteboardItems, items.count <= maxFiles else { return [] }

            return (pasteboard.readObjects(
                forClasses: [NSURL.self],
                options: [.urlReadingFileURLsOnly: true]
            ) as? [URL] ?? []).filter { $0.isFileURL && !$0.hasDirectoryPath }
        }
    }
#endif
