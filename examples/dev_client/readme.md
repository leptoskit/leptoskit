# LeptosKit

The app you keep on a phone while you work. `leptoskit dev` prints a QR code for the guest it is serving. Scan it here, or paste the address, and the phone runs that guest. It replaces itself when you save.

The address has to be on the local network: a private IP, `localhost`, or a `.local` name, `http` or `https`, with no username or query. A computer in the same [Tailscale](https://tailscale.com/kb/1017/install) network counts too, by its address or its `.ts.net` name. An address on the internet needs a name and `https`, and the app asks before it opens one from a code. A release build will not run the unsigned guest.

```sh
cd examples/dev_client
cargo test
# on a machine with the Android SDK or Xcode:
leptoskit build --platform android
leptoskit build --platform ios          # an iPhone
leptoskit native build ios-simulator    # the simulator, which has no camera: paste the address
```

`leptoskit review --phone` prints a code too. The app then runs a change before and after it, switches when you do so on the computer, and tells the review which screen you are on, so it can outline what is different. See [Guided reviews](https://leptoskit.dev/docs/guide/45-guided-reviews.html).

A review's page on the phone has **Open in the app**, a link such as `leptoskit://open?url=<address>`, with the address percent-encoded. Any page can have such a link, so the app says which computer it leads to and waits for a press on **Open**.

An emulator reaches the computer at `http://10.0.2.2:<port>/_leptoskit/dev/<token>`. A phone on the same Wi-Fi uses the address in the QR code, which `leptoskit dev --expose-guests` prints with the run's token.
