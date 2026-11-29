import UIKit

/// Painting a `Vector` commits a Core Animation transaction, and that commit lays a pending layout out.
/// The layout asks the view to paint again; before the fix, that second paint trapped while the first
/// paint held its layers exclusively.
extension UIKitControls {
    func vectorPaintReentryControls() throws {
        guard let root = window?.rootViewController?.view else {
            record(false, "vector control has a root view")

            return
        }

        let host = UIView(frame: CGRect(x: 0, y: 0, width: 40, height: 40))
        root.addSubview(host)
        defer { host.removeFromSuperview() }

        let vector = VectorView(frame: host.bounds)
        host.addSubview(vector)
        root.layoutIfNeeded()

        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        func drawing(_ outline: String) throws -> VectorDrawing {
            try decoder.decode(VectorDrawing.self, from: Data("""
            {"view_box":{"min_x":0,"min_y":0,"width":10,"height":10},
             "paths":[{"data":"\(outline)","fill":4278190335}]}
            """.utf8))
        }

        vector.drawing = try drawing("M 0 0 L 10 0 L 10 10 L 0 10 Z")
        root.layoutIfNeeded()

        // The commit inside this paint lays the pending layout out, painting again.
        vector.setNeedsLayout()
        vector.drawing = try drawing("M 0 0 L 5 5 L 0 5 Z")

        let shapes = vector.layer.sublayers?.compactMap { $0 as? CAShapeLayer } ?? []
        record(shapes.count == 1, "a layout during a vector paint keeps one fill layer")
        record(
            shapes.first?.path?.boundingBoxOfPath == CGRect(x: 0, y: 0, width: 20, height: 20),
            "a layout during a vector paint keeps the newest drawing")
    }
}
