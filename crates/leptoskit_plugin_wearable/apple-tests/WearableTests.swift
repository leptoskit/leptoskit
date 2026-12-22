import Testing
@testable import LeptosKitWearable

@Test func runningTotalsReportWhatEachAdds() {
    var totals = RunningTotals(startMs: 1_000)
    #expect(totals.added(kind: 4, total: 0, endMs: 1_500) == nil)
    #expect(totals.added(kind: 4, total: 12, endMs: 2_000) == .init(startMs: 1_000, amount: 12))
    #expect(totals.added(kind: 4, total: 12, endMs: 3_000) == nil)
    #expect(totals.added(kind: 4, total: 20, endMs: 4_000) == .init(startMs: 2_000, amount: 8))
    // Each kind keeps its own total.
    #expect(totals.added(kind: 6, total: 1.5, endMs: 4_000) == .init(startMs: 1_000, amount: 1.5))
    // Two updates can swap places on their way to the main actor.
    #expect(totals.added(kind: 4, total: 25, endMs: 3_500) == nil)
    #expect(totals.added(kind: 4, total: 26, endMs: 5_000) == .init(startMs: 4_000, amount: 6))
}
