import AppKit

/// A view that is a table, a row or a cell to VoiceOver when the app says so with a role.
///
/// AppKit asks which of these methods a view stands behind before it offers what they return, so any other view says
/// nothing about tables.
class TablePartView: NSView {
    private static let ofTables: Set<Selector> = [
        #selector(NSView.accessibilityRows), #selector(NSView.accessibilityVisibleRows),
        #selector(NSView.accessibilityRowCount), #selector(NSView.accessibilityColumnCount),
        #selector(NSView.accessibilityVisibleCells), #selector(NSView.accessibilityCell(forColumn:row:))
    ]
    private static let ofCells: Set<Selector> = [
        #selector(NSView.accessibilityRowIndexRange), #selector(NSView.accessibilityColumnIndexRange)
    ]
    /// VoiceOver holds on to it no more than to a view, so the header does.
    private var headerWords: NSAccessibilityElement?

    private static let ofBoth: Set<Selector> = [
        #selector(NSView.accessibilityColumnHeaderUIElements), #selector(NSView.accessibilityRowHeaderUIElements)
    ]

    override func isAccessibilitySelectorAllowed(_ selector: Selector) -> Bool {
        if Self.ofTables.contains(selector) { return TableParts.isTable(self) }

        if Self.ofCells.contains(selector) { return TableParts.isCell(self) }

        if Self.ofBoth.contains(selector) { return TableParts.isTable(self) || TableParts.isCell(self) }

        if selector == #selector(NSView.accessibilityIndex) { return TableParts.isRow(self) }

        return super.isAccessibilitySelectorAllowed(selector)
    }

    override func accessibilityRows() -> [Any]? { TableParts.isTable(self) ? TableParts.rows(of: self) : nil }

    override func accessibilityVisibleRows() -> [Any]? { accessibilityRows() }

    override func accessibilityRowCount() -> Int { TableParts.isTable(self) ? TableParts.rowCount(of: self) : 0 }

    override func accessibilityColumnCount() -> Int { TableParts.isTable(self) ? TableParts.columnCount(of: self) : 0 }

    override func accessibilityVisibleCells() -> [Any]? {
        TableParts.isTable(self) ? TableParts.rows(of: self).flatMap { TableParts.cells(of: $0) } : nil
    }

    override func accessibilityCell(forColumn column: Int, row: Int) -> Any? {
        TableParts.cell(in: self, at: .init(row: row, column: column))
    }

    override func accessibilityColumnHeaderUIElements() -> [Any]? { headers("columnheader", \.column) }

    override func accessibilityRowHeaderUIElements() -> [Any]? { headers("rowheader", \.row) }

    override func accessibilityIndex() -> Int {
        TableParts.isRow(self) ? TableParts.rows(of: TableParts.table(of: self)).firstIndex(of: self) ?? 0 : 0
    }

    override func accessibilityRowIndexRange() -> NSRange { range(\.row) }

    override func accessibilityColumnIndexRange() -> NSRange { range(\.column) }

    /// All headers of a table, or those of a cell. A header isn't its own.
    private func headers(_ role: String, _ side: KeyPath<TableParts.Place, Int>) -> [Any]? {
        if TableParts.isTable(self) { return TableParts.headers(of: self, role: role) { _ in true } }

        guard TableParts.isCell(self), let place = TableParts.place(of: self) else { return nil }

        return TableParts.headers(of: TableParts.table(of: self), role: role) {
            $0[keyPath: side] == place[keyPath: side]
        }
        .filter { $0 !== self }
        .map { header -> Any in
            if let words = (header as? TablePartView)?.words() { return words }

            return header
        }
    }

    /// The words of a header with a control in it, such as the one that sorts a column. VoiceOver says the header
    /// before each cell, and would say the control and then its name again. A header that is only text stays itself.
    private func words() -> NSAccessibilityElement? {
        guard holdsControl(self) else { return nil }
        let words = headerWords ?? NSAccessibilityElement()
        headerWords = words
        words.setAccessibilityRole(.staticText)
        words.setAccessibilityParent(self)
        words.setAccessibilityFrameInParentSpace(bounds)
        words.setAccessibilityValue(spokenWords)

        return words
    }

    private func holdsControl(_ view: NSView) -> Bool {
        view.subviews.contains { $0 is PressView || $0 is NSControl || holdsControl($0) }
    }

    private func range(_ side: KeyPath<TableParts.Place, Int>) -> NSRange {
        TableParts.isCell(self)
            ? TableParts.place(of: self).map { NSRange(location: $0[keyPath: side], length: 1) }
                ?? NSRange(location: NSNotFound, length: 0)
            : NSRange(location: NSNotFound, length: 0)
    }
}
