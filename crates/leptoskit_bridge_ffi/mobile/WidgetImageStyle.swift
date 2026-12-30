import LeptosKitBridge
import UIKit

/// File-backed images remain synchronous and reject remote image sources.
@MainActor
enum WidgetImageStyle {
    static func apply(_ props: WidgetProps, to widget: UIView) throws {
        guard let image = widget as? UIImageView else { return }
        image.contentMode = .scaleAspectFit

        if image is NativeRiveImageView { return }

        image.image = try props.source.flatMap(shown)
    }

    /// A debug build stops on a picture it cannot show; a release build logs it and shows nothing.
    private static func shown(_ source: String) throws -> UIImage? {
        #if DEBUG
        return try load(source)
        #else
        do {
            return try load(source)
        } catch let failure as RuntimeFailure {
            NativeLog.error(NativeLog.render, failure.message)
            return nil
        }
        #endif
    }

    /// The picture an `asset://` path, a `file://` URL, or a file's own path names.
    private static func load(_ source: String) throws -> UIImage {
        if let asset = try BundledAsset.url(source) {
            guard let loaded = UIImage(contentsOfFile: asset.path) else {
                throw RuntimeFailure(
                    message: "Image \(source) is not in the app bundle, or is not a PNG, JPEG, or WebP "
                        + "(looked at \(asset.path))")
            }

            return loaded
        }

        let file = source.hasPrefix("/") ? URL(fileURLWithPath: source) : URL(string: source)

        guard let file, file.isFileURL, let loaded = UIImage(contentsOfFile: file.path) else {
            throw RuntimeFailure(message: "Image \(source) is not a picture in a local file")
        }

        return loaded
    }
}

/// `asset://<path>`: a file in the app's `assets/` folder, which `leptoskit build` copies into the
/// bundle's own `assets` folder. iOS 14 and later decode PNG, JPEG, and WebP.
enum BundledAsset {
    private static let scheme = "asset://"

    /// The bundled file `source` names, or nil when it is not an asset source.
    static func url(_ source: String) throws -> URL? {
        guard source.hasPrefix(scheme) else { return nil }
        let path = String(source.dropFirst(scheme.count))
        let segments = path.split(separator: "/", omittingEmptySubsequences: false)

        guard !path.isEmpty, !path.contains("\\"), !path.contains("\0"),
            segments.allSatisfy({ $0 != "" && $0 != "." && $0 != ".." })
        else {
            throw RuntimeFailure(message: "\(source) is not an asset path inside the app's assets folder")
        }
        guard let resources = Bundle.main.resourceURL else {
            throw RuntimeFailure(message: "The app bundle has no resources for \(source)")
        }

        return resources.appendingPathComponent("assets").appendingPathComponent(path)
    }
}
