import CoreGraphics

/// Shared widget properties decoded from native render transactions.
struct WidgetProps: Decodable {
    /// The `id` the app gave the element, which a popover names as its anchor and an overlay as what
    /// takes focus when it opens.
    let id: String?
    let text: String?
    let source: String?
    let placeholder: String?
    /// What the field holds, as HTML's `autocomplete`; read it through `textContent`.
    let autocomplete: String?
    var value: String?
    let checked: Bool?
    let slider: WidgetSlider?
    let progress: WidgetProgress?
    let running: Bool?
    let focused: Bool?
    /// The serial of a one-shot focus request, present only in the
    /// transaction that makes the request: see `Element::focus_on`.
    let focusRequest: UInt64?
    let accessibilityLabel: String?
    let color: UInt32?
    let background: UInt32?
    let enabled: Bool?
    let hidden: Bool?
    let clip: Bool?
    let cornerRadius: CGFloat?
    let borderWidth: CGFloat?
    let borderWidths: WidgetBorderWidths?
    /// The padding and borders around a label's or a field's text: its frame is the border box.
    let contentInsets: WidgetInsets?
    let borderColor: UInt32?
    let opacity: CGFloat?
    let fontSize: CGFloat?
    let fontWeight: String?
    /// Whether text draws in its font's italic style.
    let italic: Bool?
    /// The family the app declared that text draws in; nil or `.system` draws the system font.
    let fontFamily: WidgetFontFamily?
    let lineHeight: WidgetLineHeight?
    let textAlign: String?
    /// Layout and text writing direction: `"Ltr"` or `"Rtl"`.
    let direction: String?
    /// Inline styled text runs on `Text` / `RichText`.
    let spans: [WidgetTextSpan]?
    /// Options for a native `Select` picker.
    let selectOptions: [WidgetSelectOption]?
    let drawing: VectorDrawing?
    let aria: WidgetAria?
    let scrollOffset: ScrollOffset?
    let transform: WidgetTransform?
    let animation: WidgetAnimation?
    /// The scene a `Scene3d` shows; Rust draws it, see `NativeScene3dView`.
    let scene3d: UInt32?
    /// The player a `Video` shows; the `video` plugin owns it.
    let video: UInt32?
    /// The session a `Camera` shows; the `camera` plugin owns it.
    let camera: UInt32?
    /// The session a `Map` shows; the `maps` plugin owns it.
    let map: UInt32?
    /// The session a `LivePhoto` shows; the `live-photo` plugin owns it.
    let livePhoto: UInt32?
    /// Which keyboard a text field asks for. iOS shapes its keyboard from it;
    /// macOS has no touch keyboard and ignores it.
    let keyboard: String?
    /// Whether the field refuses edits but stays selectable and copyable.
    let readOnly: Bool?
    /// The longest value the field accepts, in characters.
    let maxLength: Int?
    /// How typing is capitalized. iOS applies it; macOS ignores it.
    let capitalize: String?
    /// Whether the field corrects spelling while typing.
    let autocorrect: Bool?
    /// What the return key is named. iOS applies it; macOS ignores it.
    let submitLabel: String?
    /// Whether a `Modal` or `Popover` is showing, and where.
    let overlay: WidgetOverlay?
    /// The app's own choice of `light` or `dark`, or `system` to follow the device. Only the root's counts.
    let appearance: String?
    /// The hint a Mac window shows while the pointer rests over the widget. Phones are never sent one.
    var tooltip: String?
    /// Why the widget wants to hear the pointer enter and leave, or nil when it does not.
    var tracksHover: String?
    /// Whether the widget wants to hear a secondary click.
    var tracksContextMenu: Bool?
    /// The less common properties the guest keeps by name, such as `focus_ring`.
    let extra: WidgetExtraProps?
}

/// Per-edge border widths, matching `BorderWidths`.
struct WidgetBorderWidths: Decodable, Equatable {
    let top: CGFloat
    let right: CGFloat
    let bottom: CGFloat
    let left: CGFloat

    var isUniform: Bool { top == right && right == bottom && bottom == left }
    var any: Bool { top > 0 || right > 0 || bottom > 0 || left > 0 }
}

/// The space between a text widget's edges and its text, matching `NativeProps::content_insets`.
struct WidgetInsets: Decodable, Equatable {
    static let zero = Self(top: 0, right: 0, bottom: 0, left: 0)

    let top: CGFloat
    let right: CGFloat
    let bottom: CGFloat
    let left: CGFloat

    /// The part of `rect` inside the insets, never smaller than nothing. Top is the smaller `y`.
    func inset(_ rect: CGRect) -> CGRect {
        CGRect(
            x: rect.minX + left, y: rect.minY + top,
            width: max(0, rect.width - left - right), height: max(0, rect.height - top - bottom))
    }
}

/// One inline styled run of text, matching `TextSpan`.
struct WidgetTextSpan: Decodable, Equatable {
    let text: String
    let color: UInt32?
    let background: UInt32?
    let fontWeight: String?
    let italic: Bool?
}

/// One selectable option for a native `Select` widget.
struct WidgetSelectOption: Decodable, Equatable {
    let value: String
    let label: String
    let disabled: Bool?
    /// The heading this option and its neighbours with the same one are under.
    let group: String?
}

/// The named properties of `NativeProps::extra` that hosts act on. Each value
/// arrives tagged with its type, as `{"Str":"drawn"}`.
struct WidgetExtraProps: Decodable, Equatable {
    /// `drawn` when the app draws the control's focus indicator: `Element::draws_own_focus`.
    let focusRing: WidgetTaggedValue?
    /// Whether a checkbox is half ticked: `Element::indeterminate`.
    let indeterminate: WidgetTaggedValue?
    /// The language tag of what the element holds: `Element::language`.
    let lang: WidgetTaggedValue?
}

/// One `PropValue`, tagged with its type. Hosts read only these two so far.
struct WidgetTaggedValue: Decodable, Equatable {
    let string: String?
    let bool: Bool?

    enum CodingKeys: String, CodingKey {
        case string = "Str"
        case bool = "Bool"
    }
}

/// What a `Modal` or `Popover` shows, as `Element::modal` and `Element::popover` set it.
struct WidgetOverlay: Decodable, Equatable {
    let open: Bool
    /// The `id` of the element a popover hangs from. A modal has none.
    let anchor: String?
    /// The side of the anchor a popover opens on, such as `above_end`. Unset means `below_start`.
    let placement: String?
    /// The `id` of the element inside that takes focus when the overlay opens.
    let initialFocus: String?
}

extension WidgetProps {
    /// Whether the app draws this control's focus indicator itself, so the
    /// host must not draw a focus ring of its own around it.
    var drawsOwnFocus: Bool { extra?.focusRing?.string == "drawn" }

    /// Whether a checkbox is half ticked, which is shown instead of `checked`.
    var isMixed: Bool { extra?.indeterminate?.bool == true }

    /// The language the app names for what the element holds.
    var language: String? { extra?.lang?.string }

    /// Whether the app paints the control's background, border, or corners,
    /// which replace a field's or button's own chrome: `NativeProps::is_custom_drawn`.
    var isCustomDrawn: Bool {
        background != nil || borderWidth != nil || borderWidths?.any == true || cornerRadius != nil
    }

    /// Whether layout and writing direction are right-to-left.
    var isRtl: Bool { direction == "Rtl" }

    /// The first `autocomplete` token password managers read on every platform.
    var textContent: TextContent? {
        autocomplete?.lowercased().split(whereSeparator: \.isWhitespace)
            .lazy.compactMap { TextContent(rawValue: String($0)) }.first
    }
}

/// How tall each line of text is, as `LineHeight` sends it: a multiple of the font size, or points.
struct WidgetLineHeight: Decodable, Equatable {
    let relative: CGFloat?
    let fixed: CGFloat?

    /// The height in points of every line of text set at `fontSize`, or nil
    /// to keep the font's own line height.
    func points(fontSize: CGFloat) -> CGFloat? {
        guard let points = relative.map({ $0 * fontSize }) ?? fixed, points.isFinite, points > 0 else { return nil }

        return points
    }
}

/// What a text field holds, which the platform's content type tells AutoFill and password managers.
enum TextContent: String {
    case username, email
    case currentPassword = "current-password"
    case newPassword = "new-password"
}

struct WidgetAria: Decodable, Equatable {
    let role: String?
    let ariaLevel: UInt32?
    let ariaHidden: Bool?
    let ariaLive: String?
    let ariaLiveText: String?
    let ariaExpanded: Bool?
    let ariaSelected: Bool?
    let ariaChecked: String?
    let ariaPressed: String?
    let ariaBusy: Bool?
    let ariaInvalid: String?
    let ariaRequired: Bool?
    let ariaReadOnly: Bool?
    let ariaModal: Bool?
    let ariaCurrent: String?
    let ariaPosInSet: UInt32?
    let ariaSetSize: UInt32?
    let ariaDescription: String?
    let ariaRoleDescription: String?
    let ariaValueText: String?
    let valueText: String?
    let tabIndex: Int32?
    /// What has no property of its own, such as `aria-rowindex`.
    var ariaExtra: [String: String]?

    /// Rust serializes `aria_value_text`; keep `valueText` for legacy fixtures.
    var resolvedValueText: String? { ariaValueText ?? valueText }

    /// Whether this is the chosen or current one among its neighbours. The same rule as `Aria::is_chosen`
    /// in `leptoskit_native`.
    var isChosen: Bool {
        ariaSelected == true || (ariaCurrent ?? "false") != "false"
            || (role == "radio" || role == "menuitemradio") && ariaChecked == "true"
    }

    /// Roles read as one thing, with nothing to find inside. The same list as `Role::reads_as_one` in
    /// `leptoskit_native`.
    static let readAsOne: Set = [
        "button", "checkbox", "heading", "img", "link", "math", "menuitem", "menuitemcheckbox", "menuitemradio",
        "meter", "option", "paragraph", "progressbar", "radio", "scrollbar", "separator", "slider", "switch",
        "tab", "term", "time", "tooltip"
    ]
}

/// Where a scroll view's content is scrolled to, in points, as `Element::scroll_offset` sets it.
struct ScrollOffset: Decodable, Equatable {
    let offsetX: CGFloat
    let offsetY: CGFloat
    /// Unset means the content jumps there.
    let animated: Bool?

    private enum CodingKeys: String, CodingKey {
        case offsetX = "x", offsetY = "y", animated
    }
}

/// The guest validates the range and step grid. UIKit uses a normalized Float
/// coordinate so large Double ranges do not overflow UISlider.
struct WidgetSlider: Decodable {
    let min: Double
    let max: Double
    let value: Double
    let step: Double?

    static let initial = Self(min: 0, max: 1, value: 0, step: nil)
    var coordinate: Float { Float((value - min) / (max - min)) }

    func proposal(_ coordinate: Float) -> Double {
        let value = min + Double(Swift.max(0, Swift.min(1, coordinate))) * (max - min)

        return snapped(value)
    }

    func snapped(_ proposal: Double) -> Double {
        let value = Swift.max(min, Swift.min(max, proposal))

        guard let step else { return value }
        let candidate = ((max - min) / step).rounded()
        let boundary = min + candidate * step
        let tolerance = Swift.max(boundary.ulp, max.ulp)
        let last = boundary <= max || abs(boundary - max) <= tolerance
            ? candidate : Swift.max(candidate - 1, 0)
        let index = Swift.max(0, Swift.min(last, ((value - min) / step).rounded()))

        return Swift.max(min, Swift.min(max, min + index * step))
    }
}

/// Rust's externally tagged `FontFamily` enum: "system" or {"declared": 0}.
enum WidgetFontFamily: Decodable, Equatable {
    case system
    case declared(UInt32)

    private enum CodingKeys: String, CodingKey { case declared }

    init(from decoder: Decoder) throws {
        if let text = try? decoder.singleValueContainer().decode(String.self), text == "system" {
            self = .system
        } else {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            self = .declared(try container.decode(UInt32.self, forKey: .declared))
        }
    }

    /// The declared family's position in `fonts.json`, or nil for the system font.
    var declared: UInt32? {
        if case let .declared(family) = self { family } else { nil }
    }
}

/// Rust's externally tagged Progress enum: "indeterminate" or {"determinate": 0.5}.
enum WidgetProgress: Decodable {
    case indeterminate
    case determinate(Float)

    private enum CodingKeys: String, CodingKey { case determinate }

    init(from decoder: Decoder) throws {
        if let text = try? decoder.singleValueContainer().decode(String.self), text == "indeterminate" {
            self = .indeterminate
        } else {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            self = .determinate(try container.decode(Float.self, forKey: .determinate))
        }
    }
}
