import UIKit

/// The one update message quiet code push shows: a small card above the bottom
/// safe area announcing an eligible download. It offers
/// no way to restart, never takes focus or blocks the guest, follows the system
/// appearance and Dynamic Type, and is announced once. Dismissing it hides it in
/// every scene, including after a cold start with the same staged bundle.
@MainActor
final class MobileUpdateNotice: UIView {
    static let identifier = "leptoskit-update-notice"
    static let message = "Update downloaded."
    let dismiss = UIButton(configuration: .plain())
    private let text = UILabel()
    private let row = UIStackView()
    private static let inset: CGFloat = 12
    private static let margin: CGFloat = 16
    private static let maximumWidth: CGFloat = 440

    init(onDismiss: @escaping () -> Void) {
        super.init(frame: .zero)
        accessibilityIdentifier = Self.identifier
        translatesAutoresizingMaskIntoConstraints = false
        layer.cornerRadius = 14
        layer.cornerCurve = .continuous
        clipsToBounds = true

        let material = UIVisualEffectView(effect: UIBlurEffect(style: .systemThickMaterial))
        material.translatesAutoresizingMaskIntoConstraints = false
        addSubview(material)

        text.text = Self.message
        text.font = .preferredFont(forTextStyle: .footnote)
        text.adjustsFontForContentSizeCategory = true
        text.textColor = .label
        text.numberOfLines = 0
        text.accessibilityIdentifier = "leptoskit-update-notice-text"

        dismiss.configuration?.image = UIImage(systemName: "xmark")
        dismiss.configuration?.preferredSymbolConfigurationForImage = .init(textStyle: .footnote)
        dismiss.configuration?.baseForegroundColor = .secondaryLabel
        dismiss.accessibilityIdentifier = "leptoskit-update-dismiss"
        dismiss.accessibilityLabel = "Dismiss"
        dismiss.setContentCompressionResistancePriority(.required, for: .horizontal)
        dismiss.setContentHuggingPriority(.required, for: .horizontal)
        dismiss.addAction(UIAction { _ in onDismiss() }, for: .touchUpInside)

        row.addArrangedSubview(text)
        row.addArrangedSubview(dismiss)
        row.spacing = 8
        row.alignment = .center
        row.translatesAutoresizingMaskIntoConstraints = false
        material.contentView.addSubview(row)
        NSLayoutConstraint.activate([
            material.topAnchor.constraint(equalTo: topAnchor),
            material.leadingAnchor.constraint(equalTo: leadingAnchor),
            material.trailingAnchor.constraint(equalTo: trailingAnchor),
            material.bottomAnchor.constraint(equalTo: bottomAnchor),
            row.topAnchor.constraint(equalTo: material.contentView.topAnchor, constant: Self.inset),
            row.leadingAnchor.constraint(equalTo: material.contentView.leadingAnchor, constant: Self.inset),
            row.trailingAnchor.constraint(equalTo: material.contentView.trailingAnchor, constant: -Self.inset / 2),
            row.bottomAnchor.constraint(equalTo: material.contentView.bottomAnchor, constant: -Self.inset)
        ])
    }

    required init?(coder: NSCoder) { nil }

    /// Pins the card to the bottom of `view`, above the home indicator and keyboard.
    func present(in view: UIView, announce: Bool) {
        view.addSubview(self)
        let width = widthAnchor.constraint(equalToConstant: Self.maximumWidth)
        width.priority = .defaultHigh
        NSLayoutConstraint.activate([
            width,
            centerXAnchor.constraint(equalTo: view.centerXAnchor),
            leadingAnchor.constraint(
                greaterThanOrEqualTo: view.safeAreaLayoutGuide.leadingAnchor, constant: Self.margin),
            trailingAnchor.constraint(
                lessThanOrEqualTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -Self.margin),
            bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor, constant: -Self.margin)
        ])

        if announce { UIAccessibility.post(notification: .announcement, argument: Self.message) }
    }
}
