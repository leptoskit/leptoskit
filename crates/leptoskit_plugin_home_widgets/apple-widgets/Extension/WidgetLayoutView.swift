import AppIntents
import SwiftUI
import WidgetKit
#if canImport(LeptosKitWidgetContent)
import LeptosKitWidgetContent
#endif

/// Draws one picture of a widget at the size the system asks for.
struct WidgetPictureView: View {
    let content: WidgetContent?
    let picture: WidgetPicture?
    /// What the widget is called, for the moment before the app has published.
    let name: String
    @Environment(\.widgetFamily) private var family

    var body: some View {
        Group {
            if let content, let node = picture?.layout(at: size) {
                WidgetNodeView(node: node, kind: content.kind, opensLinks: family != .systemSmall)
                    .frame(
                        maxWidth: .infinity, maxHeight: .infinity,
                        alignment: isLockScreen ? .center : .topLeading
                    )
            } else {
                Text(name)
                    .font(.headline)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .containerBackground(for: .widget) {
            if let background = content?.background {
                WidgetPaintView(paint: background)
            } else {
                Rectangle().fill(.background)
            }
        }
        .widgetURL(content?.link)
    }

    private var size: WidgetSize {
        switch family {
        case .systemMedium: .medium
        case .systemLarge: .large
        case .systemExtraLarge: .extraLarge

        #if os(iOS)
        case .accessoryInline: .lockInline
        case .accessoryCircular: .lockCircular
        case .accessoryRectangular: .lockRectangular
        #endif
        default: .small
        }
    }

    private var isLockScreen: Bool {
        size.rawValue >= WidgetSize.lockInline.rawValue
    }
}

private struct WidgetPaintView: View {
    let paint: WidgetPaint
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        paint.color(scheme)
    }
}

extension WidgetPaint {
    func color(_ scheme: ColorScheme) -> Color {
        let value = scheme == .dark ? dark : light
        let part = { (shift: UInt32) in Double((value >> shift) & 0xFF) / 255 }

        return Color(.sRGB, red: part(16), green: part(8), blue: part(0), opacity: part(24))
    }
}

extension WidgetTextStyle {
    /// The Mac's text styles are smaller than the iPhone's, so the two take
    /// different ones to read alike.
    var font: Font {
        #if os(macOS)
        switch self {
        case .body: .body
        case .headline: .headline
        case .display: .title.weight(.semibold)
        case .caption: .subheadline
        case .label: .subheadline.weight(.semibold)
        }
        #else
        switch self {
        case .body: .subheadline
        case .headline: .headline
        case .display: .title.weight(.semibold)
        case .caption: .footnote
        case .label: .footnote.weight(.semibold)
        }
        #endif
    }
}

struct WidgetNodeView: View {
    let node: WidgetNode
    let kind: String
    /// A small widget has one link, the widget's own.
    let opensLinks: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.widgetRenderingMode) private var rendering

    var body: some View {
        switch node.kind {
        case .stack(let stack): stackView(stack)
        case .text(let text): textView(text)
        case .symbol(let icon, let style, let paint):
            Image(systemName: icon.symbol)
                .font(style.font)
                .foregroundStyle(ink(paint, dim: style == .caption))
                .accessibilityHidden(true)
        case .progress(let fraction, let paint):
            ProgressView(value: fraction)
                .progressViewStyle(.linear)
                .tint(isFullColor ? paint?.color(scheme) : nil)
        case .button(let button): buttonView(button)
        case .spacer: Spacer(minLength: 0)
        }
    }

    @ViewBuilder
    private func stackView(_ stack: WidgetStack) -> some View {
        let children = ForEach(Array(stack.children.enumerated()), id: \.offset) { _, child in
            WidgetNodeView(node: child, kind: kind, opensLinks: opensLinks)
                .modifier(Fill(row: stack.isRow, child: child))
        }

        if stack.isRow {
            HStack(alignment: stack.align.vertical, spacing: stack.gap) { children }
        } else {
            VStack(alignment: stack.align.horizontal, spacing: stack.gap) { children }
        }
    }

    private func textView(_ text: WidgetText) -> some View {
        Text(text.value)
            .font(text.style.font)
            .foregroundStyle(ink(text.paint, dim: text.style == .caption))
            .lineLimit(text.lines)
            // One line has nowhere else to go; more can wrap first.
            .minimumScaleFactor(text.lines == 1 ? 0.6 : 0.85)
            .privacySensitive(text.isPrivate)
    }

    @ViewBuilder
    private func buttonView(_ button: WidgetButton) -> some View {
        if !button.opens {
            Button(intent: WidgetPressIntent(kind: kind, button: button.id)) {
                buttonLabel(button)
            }
            .buttonStyle(.plain)
        } else if let link = button.link, opensLinks {
            Link(destination: link) { buttonLabel(button) }
        } else {
            // A press goes through to the widget, which opens the app.
            buttonLabel(button).accessibilityAddTraits(.isButton)
        }
    }

    private func buttonLabel(_ button: WidgetButton) -> some View {
        HStack(spacing: 5) {
            if let icon = button.icon {
                Image(systemName: icon.symbol).accessibilityHidden(true)
            }

            Text(button.label).lineLimit(1).minimumScaleFactor(0.8)
        }
        .font(WidgetTextStyle.label.font)
        .foregroundStyle(ink(button.ink, dim: false))
        .padding(.horizontal, 10)
        .frame(maxWidth: node.fill ? .infinity : nil, minHeight: Self.buttonHeight)
        .background(buttonSurface(button), in: Self.buttonShape)
        .overlay {
            if let edge = button.edge {
                Self.buttonShape.strokeBorder(
                    isFullColor ? AnyShapeStyle(edge.color(scheme)) : AnyShapeStyle(.tertiary)
                )
            }
        }
        .contentShape(Self.buttonShape)
        .widgetAccentable()
        .accessibilityLabel(button.spoken.isEmpty ? button.label : button.spoken)
    }

    /// Tinted, a button with an edge keeps only that, so the ones without still
    /// stand out.
    private func buttonSurface(_ button: WidgetButton) -> AnyShapeStyle {
        button.edge != nil && !isFullColor ? AnyShapeStyle(.clear) : surface(button.surface)
    }

    private static let buttonShape = RoundedRectangle(cornerRadius: 10, style: .continuous)

    #if os(macOS)
    private static let buttonHeight = 32.0
    #else
    private static let buttonHeight = 44.0
    #endif

    /// The system tints or fades a widget on the Lock Screen, in StandBy, and
    /// on a Mac desktop that isn't in front. Colours chosen for the app's own
    /// background would lose their contrast there.
    private var isFullColor: Bool { rendering == .fullColor }

    private func ink(_ paint: WidgetPaint?, dim: Bool) -> AnyShapeStyle {
        if let paint, isFullColor { return AnyShapeStyle(paint.color(scheme)) }
        return dim ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary)
    }

    private func surface(_ paint: WidgetPaint?) -> AnyShapeStyle {
        if let paint, isFullColor { return AnyShapeStyle(paint.color(scheme)) }
        return AnyShapeStyle(.quaternary)
    }
}

/// Shares a stack's remaining space with a child that asks for it.
private struct Fill: ViewModifier {
    let row: Bool
    let child: WidgetNode

    func body(content: Content) -> some View {
        content.frame(
            maxWidth: child.fill && row ? .infinity : nil,
            maxHeight: child.fill && !row && !child.isButton ? .infinity : nil,
            alignment: child.alignment
        )
        // Text takes the height it needs before a spacer takes any.
        .layoutPriority(child.isSpacer ? -1 : 0)
    }
}

extension WidgetNode {
    /// In a column, a button that fills takes the width and keeps its height.
    fileprivate var isButton: Bool {
        if case .button = kind { true } else { false }
    }

    fileprivate var isSpacer: Bool {
        if case .spacer = kind { true } else { false }
    }

    /// Where the node's content sits when it is given more room than it needs.
    fileprivate var alignment: Alignment {
        guard case .stack(let stack) = kind else { return .leading }
        return stack.isRow
            ? Alignment(horizontal: .leading, vertical: stack.align.vertical)
            : Alignment(horizontal: stack.align.horizontal, vertical: .top)
    }
}

extension WidgetAlign {
    fileprivate var horizontal: HorizontalAlignment {
        switch self {
        case .start: .leading
        case .center: .center
        case .end: .trailing
        }
    }

    fileprivate var vertical: VerticalAlignment {
        switch self {
        case .start: .top
        case .center: .center
        case .end: .bottom
        }
    }
}
