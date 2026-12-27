#if os(macOS)
    import Foundation
    import LeptosKitBridge
    import UniformTypeIdentifiers

    /// One window's event queue and the most recent batch of dropped file handles.
    @MainActor
    final class DocumentDrops {
        private weak var target: NativeFileDropView?
        private var events: [Data] = []
        private var waiter: (UUID, CheckedContinuation<Data, Error>)?
        private var batch: UInt32 = 0
        private var files: [File] = []
        private var reader: DocumentReadJob?

        func attach(to context: NativePluginContext) throws {
            if target != nil { return }

            let owner = try context.requireAttachedOwner()

            guard let view = owner.view as? NativeFileDropView else { throw PluginError.unavailable }

            guard view.fileDragHandler == nil else { throw PluginError.busy }

            target = view
            view.fileDragHandler = { [weak self] event in self?.receive(event) ?? false }
        }

        func setAccepting(_ accepting: Bool) {
            target?.acceptsFileDrop = accepting
        }

        func close() {
            target?.fileDragHandler = nil
            target?.acceptsFileDrop = true
            target = nil
            reader?.cancel()
            files.removeAll()
            events.removeAll()
            cancelWait()
        }

        func next() async throws -> Data {
            try Task.checkCancellation()

            guard waiter == nil else { throw PluginError.busy }

            if !events.isEmpty { return events.removeFirst() }

            let identifier = UUID()

            return try await withTaskCancellationHandler {
                try await withCheckedThrowingContinuation { waiter = (identifier, $0) }
            } onCancel: {
                Task { @MainActor [weak self] in self?.cancelWait(identifier) }
            }
        }

        func read(batch: UInt32, index: UInt32, limit: UInt32) async throws -> Data {
            guard batch == self.batch, files.indices.contains(Int(index)) else { throw PluginError.unavailable }

            guard limit <= DocumentReader.maximum else { throw PluginError.tooLarge }

            guard reader == nil else { throw PluginError.busy }

            let file = files[Int(index)]

            guard file.size <= limit else { throw PluginError.tooLarge }

            let job = DocumentReadJob(url: file.url, limit: Int(limit))
            reader = job
            defer { reader = nil }

            return try await job.run()
        }

        @discardableResult
        func receive(_ event: NativeFileDrag) -> Bool {
            var reply = Data()
            switch event {
            case .entered(let urls):
                let entries = urls.compactMap { File($0, dropped: false) }

                guard !entries.isEmpty else { return false }

                reply.word(0)
                reply.word(UInt32(entries.count))

                for entry in entries { entry.encodeInfo(to: &reply) }
            case .left:
                reply.word(1)
            case .dropped(let urls):
                let entries = urls.compactMap { File($0, dropped: true) }

                guard !entries.isEmpty else { return false }

                batch &+= 1
                files = entries
                reply.word(2)
                reply.word(batch)
                reply.word(UInt32(entries.count))

                for entry in entries {
                    entry.encodeInfo(to: &reply)
                    reply.word(UInt32(truncatingIfNeeded: entry.size))
                    reply.word(UInt32(entry.size >> 32))
                }
            }

            if let (_, continuation) = waiter {
                waiter = nil
                continuation.resume(returning: reply)
            } else {
                if events.count == 16 { events.removeFirst() }
                events.append(reply)
            }

            return true
        }

        private func cancelWait(_ identifier: UUID? = nil) {
            guard let (pending, continuation) = waiter, identifier == nil || pending == identifier else { return }

            waiter = nil
            continuation.resume(throwing: PluginError.cancelled)
        }
    }

    private struct File {
        let url: URL
        let name: Data
        let mime: Data
        let size: UInt64

        init?(_ url: URL, dropped: Bool) {
            guard url.isFileURL else { return nil }

            self.url = url
            name = Data(url.lastPathComponent.utf8)
            var type = UTType(filenameExtension: url.pathExtension)

            if dropped {
                let scoped = url.startAccessingSecurityScopedResource()

                defer { if scoped { url.stopAccessingSecurityScopedResource() } }

                guard let values = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey, .contentTypeKey]),

                      values.isRegularFile == true, let bytes = values.fileSize, bytes >= 0 else { return nil }

                size = UInt64(bytes)
                type = values.contentType ?? type
            } else {
                size = 0
            }

            mime = Data((type?.preferredMIMEType ?? "").utf8)

            guard !name.isEmpty, name.count <= 4096, mime.count <= 4096 else { return nil }
        }

        func encodeInfo(to reply: inout Data) {
            for field in [name, mime] {
                reply.word(UInt32(field.count))
                reply.append(field)
            }
        }
    }

    private extension Data {
        mutating func word(_ value: UInt32) {
            var little = value.littleEndian
            Swift.withUnsafeBytes(of: &little) { append(contentsOf: $0) }
        }
    }
#endif
