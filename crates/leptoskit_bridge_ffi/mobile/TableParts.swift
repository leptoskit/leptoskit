#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif

/// What VoiceOver asks of a table: where a cell is, and which header stands over it.
@MainActor
enum TableParts {
    #if canImport(UIKit)
    typealias View = UIView
    #else
    typealias View = NSView
    #endif

    static let tables: Set = ["table", "grid", "treegrid"]
    static let headers: Set = ["columnheader", "rowheader"]
    static let cells: Set = ["cell", "gridcell", "columnheader", "rowheader"]

    /// The roles of the parts, and the places the app names, by the view.
    private static let parts = NSMapTable<View, Part>.weakToStrongObjects()

    /// Counted from 0.
    struct Place: Equatable {
        let row: Int
        let column: Int
    }

    private final class Part {
        let role: String
        let rowCount, rowIndex, columnCount, columnIndex: Int?

        init(_ role: String, _ aria: WidgetAria) {
            func number(_ name: String) -> Int? {
                guard let text = aria.ariaExtra?[name], let number = Int(text), number > 0 else { return nil }

                return number
            }
            self.role = role
            (rowCount, rowIndex) = (number("aria-rowcount"), number("aria-rowindex"))
            (columnCount, columnIndex) = (number("aria-colcount"), number("aria-colindex"))
        }
    }

    static func apply(_ aria: WidgetAria?, to widget: View) {
        if let aria, let role = aria.role, role == "row" || tables.contains(role) || cells.contains(role) {
            parts.setObject(Part(role, aria), forKey: widget)
        } else if parts.count > 0 {
            parts.removeObject(forKey: widget)
        }
    }

    static func isTable(_ view: View) -> Bool { isOne(of: tables, view) }

    static func isRow(_ view: View) -> Bool { isOne(of: ["row"], view) }

    static func isCell(_ view: View) -> Bool { isOne(of: cells, view) }

    private static func isOne(of wanted: Set<String>, _ view: View) -> Bool {
        parts.count > 0 && parts.object(forKey: view).map { wanted.contains($0.role) } == true
    }

    static func rows(of table: View) -> [View] { inside(table, ["row"]) }

    static func cells(of row: View) -> [View] { inside(row, cells) }

    static func rowCount(of table: View) -> Int {
        parts.object(forKey: table)?.rowCount ?? rows(of: table).count
    }

    static func columnCount(of table: View) -> Int {
        parts.object(forKey: table)?.columnCount ?? rows(of: table).map { cells(of: $0).count }.max() ?? 0
    }

    static func place(of cell: View) -> Place? {
        guard let row = around(cell, ["row"]), let table = around(row, tables),
              let rowIndex = parts.object(forKey: row)?.rowIndex.map({ $0 - 1 }) ?? rows(of: table).firstIndex(of: row),
              let columnIndex = parts.object(forKey: cell)?.columnIndex.map({ $0 - 1 })
                  ?? cells(of: row).firstIndex(of: cell)
        else { return nil }

        return Place(row: rowIndex, column: columnIndex)
    }

    static func cell(in table: View, at wanted: Place) -> View? {
        rows(of: table).lazy.flatMap { cells(of: $0) }.first { place(of: $0) == wanted }
    }

    static func headers(of table: View, role: String, where isHere: (Place) -> Bool) -> [View] {
        rows(of: table).flatMap { cells(of: $0) }
            .filter { parts.object(forKey: $0)?.role == role && place(of: $0).map(isHere) == true }
    }

    /// The views inside `view` with one of the `wanted` roles, without those inside one of them, in order.
    private static func inside(_ view: View, _ wanted: Set<String>) -> [View] {
        view.subviews.flatMap { part in
            isOne(of: wanted, part) ? [part] : inside(part, wanted)
        }
    }

    /// The view itself or the nearest one around it with one of the `wanted` roles.
    private static func around(_ view: View, _ wanted: Set<String>) -> View? {
        sequence(first: view, next: \.superview).first { isOne(of: wanted, $0) }
    }

    /// The table a view is or is in. Every plain view is a table by type, so VoiceOver asks the nearest one around a
    /// cell, which is its row.
    static func table(of view: View) -> View { around(view, tables) ?? view }

    static func cell(of view: View) -> View { around(view, cells) ?? view }
}
