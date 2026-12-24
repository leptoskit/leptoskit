#if os(iOS)
import LeptosKitBridge
import UIKit

/// Opens the app that a link to this one names, such as the link on a guided
/// review's page: `leptoskit://open?url=…`. Any page can have such a link, and
/// whoever made it decides what runs, so this asks first.
@MainActor
public enum DevClientLink {
    public static func open(_ link: URL, over window: UIWindow?) {
        let alert: UIAlertController
        if let guest = DevClientWire.linked(link.absoluteString), let host = URL(string: guest)?.host {
            alert = UIAlertController(
                title: "Open the app from \(host)?",
                message: "It runs in place of the app that is open here. Only open it if you trust whoever sent it.",
                preferredStyle: .alert
            )
            alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
            let open = UIAlertAction(title: "Open", style: .default) { _ in
                _ = DevelopmentSession.follow?(guest)
            }
            alert.addAction(open)
            alert.preferredAction = open
        } else {
            alert = UIAlertController(
                title: "This link opens no app",
                message: "Open the review again and use the link there, or scan the code on your computer.",
                preferredStyle: .alert
            )
            alert.addAction(UIAlertAction(title: "OK", style: .default))
        }
        guard var top = window?.rootViewController else { return }
        while let presented = top.presentedViewController, !presented.isBeingDismissed { top = presented }
        top.present(alert, animated: true)
    }
}
#endif
