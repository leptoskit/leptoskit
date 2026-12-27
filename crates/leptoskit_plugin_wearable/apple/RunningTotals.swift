/// Turns running totals, as workouts and pedometers report them, into the
/// amounts the wire carries: what was added since the reading before.
struct RunningTotals {
    struct Added: Equatable {
        let startMs: Int64
        let amount: Double
    }

    private let startMs: Int64
    private var last: [UInt32: (total: Double, endMs: Int64)] = [:]

    init(startMs: Int64) {
        self.startMs = startMs
    }

    /// What `total` adds to the last total of this kind, and since when. Nil
    /// when it adds nothing, or came after a later one.
    mutating func added(kind: UInt32, total: Double, endMs: Int64) -> Added? {
        let before = last[kind] ?? (0, startMs)

        guard total > before.total, endMs >= before.endMs else { return nil }
        last[kind] = (total, endMs)

        return Added(startMs: before.endMs, amount: total - before.total)
    }
}
