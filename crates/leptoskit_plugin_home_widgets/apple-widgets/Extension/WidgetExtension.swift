import AppIntents
import SwiftUI
import WidgetKit
#if canImport(LeptosKitWidgetContent)
import LeptosKitWidgetContent
#endif

/// What each `[[native.widgets]]` entry becomes. The build generates one
/// `Widget` for each, which calls this.
@MainActor
public func leptosKitWidget(
    kind: String,
    name: String,
    description: String,
    families: [WidgetFamily]
) -> some WidgetConfiguration {
    StaticConfiguration(kind: kind, provider: WidgetPictureProvider(kind: kind)) { entry in
        WidgetPictureView(content: entry.content, picture: entry.picture, name: name)
    }
    .configurationDisplayName(name)
    .description(description)
    .supportedFamilies(families)
}

struct WidgetPictureEntry: TimelineEntry {
    let date: Date
    let content: WidgetContent?
    let picture: WidgetPicture?
}

/// Reads what the app last published. The app asks for a new timeline
/// whenever it publishes, so this never schedules one itself.
struct WidgetPictureProvider: TimelineProvider {
    let kind: String

    func placeholder(in _: Context) -> WidgetPictureEntry {
        entries(from: .now)[0]
    }

    func getSnapshot(in _: Context, completion: @escaping (WidgetPictureEntry) -> Void) {
        completion(entries(from: .now)[0])
    }

    func getTimeline(
        in _: Context, completion: @escaping (Timeline<WidgetPictureEntry>) -> Void
    ) {
        completion(Timeline(entries: entries(from: .now), policy: .never))
    }

    private func entries(from now: Date) -> [WidgetPictureEntry] {
        guard let data = WidgetStore.current()?.read(kind: kind),
              let content = try? WidgetContent(data)
        else { return [WidgetPictureEntry(date: now, content: nil, picture: nil)] }

        return content.pictures(from: now).map { picture in
            WidgetPictureEntry(date: max(now, picture.from), content: content, picture: picture)
        }
    }
}

/// Hands a pressed button to the app.
struct WidgetPressIntent: AppIntent {
    static let title: LocalizedStringResource = "Press a widget button"
    // It means nothing outside the widget it was drawn in.
    static let isDiscoverable = false

    @Parameter(title: "Widget") var kind: String
    @Parameter(title: "Button") var button: String

    init() {}

    init(kind: String, button: String) {
        self.kind = kind
        self.button = button
    }

    func perform() async throws -> some IntentResult {
        guard let store = WidgetStore.current() else { return .result() }
        let shown = store.read(kind: kind)
        try store.record(WidgetStore.Press(kind: kind, button: button, at: .now))

        // The system draws the widget again when this returns, so give a
        // running app a moment to publish what the press changed. An app that
        // hasn't taken the press within a second isn't running.
        for step in 1...30 {
            try await Task.sleep(for: .milliseconds(100))

            if store.read(kind: kind) != shown || (step >= 10 && store.hasPresses) { break }
        }

        return .result()
    }
}
