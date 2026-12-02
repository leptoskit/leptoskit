# unkernel and Undroid as a playground guest

Spike on 2 December 2026, from a Linux x86_64 VM (4 CPUs, 15 GiB RAM, about 5 GiB free while the boots ran). The question was whether an in-browser Linux or Android guest, built on [unkernel](https://github.com/pithings/unkernel) and [Undroid](https://github.com/PycKamil/undroid), would show real leptoskit apps in the playground.

The short answer is no, not as a way to show the Linux or Android app. A headless Alpine boot is real, fast, and small enough to script. It runs an aarch64 binary. It does not run the GTK host, and Undroid's Android images are not something this repository can build or ship from the published project.

The playground's compiler page is unchanged. `/play/linux/` is a separate document linked from that page. It boots Alpine only when the kernel has been fetched and the site was packaged with `LEPTOSKIT_PLAY_LINUX=1`. The kernel and the disk images are not in git.

## What was actually run

unkernel `0.3.0-261130-3ef745b` (npm `unkernel`, Linux 7.3.4+, aarch64 user space). Node.js 24.23.0 has `WebAssembly.Suspending`. The VM's Node.js 22.23.5 does not (`typeof WebAssembly.Suspending` is `undefined`), and the CLI refuses that runtime. Headless Chrome 157.0.8103.50 was the only browser here. Firefox is not installed. Safari cannot be run on this Linux VM.

A static Rust hello world was cross-compiled with rustc 1.83 and Zig 0.14.1 as the linker (`-C link-self-contained=no`, target `aarch64-unknown-linux-musl`). The binary is 359 KiB, statically linked, and prints `hello-from-rust-aarch64`. It is not a leptoskit app. Building the GTK Linux host for aarch64 was not attempted: the repository pin is `nightly-2026-10-21`, the Linux UI is GTK 4, and a musl static hello does not stand in for that host.

## unkernel, measured

The npm package is `MIT AND GPL-2.0-only` because it ships the kernel. The tarball is 6,474,628 bytes (sha256 `5c1c7de2663a6ef5a66ac527c8e5eb6cbc2b815f0f5d8d08a0f6275dab77ee90`). Unpacked, the package is about 18 MiB.

| File                                                         |      Bytes |    gzip -9 |
| ------------------------------------------------------------ | ---------: | ---------: |
| `dist/unkernel.wasm`                                         | 12,692,003 |  4,806,986 |
| `dist/virgl.wasm` (guest GL, not needed for a shell)         |    490,165 |    188,108 |
| `dist/kwvk-naga.wasm` (guest Vulkan, not needed for a shell) |  1,478,539 |    462,373 |
| Alpine 3.24.4 `alpine.erofs`                                 |  4,046,848 |  3,971,078 |
| Debian 13.7 `debian.erofs`                                   | 77,791,232 | 76,916,989 |

The distro sizes and hashes match the release's `distros.json`. gzip barely shrinks them; they are already compressed. A shell page that does not enable guest GL needs the kernel plus Alpine, about 9 MiB on the wire if the wasm is gzipped, plus the SDK JavaScript (the `web.mjs` graph is about 1.7 MiB uncompressed).

`createKernel` in Node, image already on disk, guest memory 128 MiB for Alpine and 256 MiB for Debian:

| Stage                           |   Alpine |   Debian |
| ------------------------------- | -------: | -------: |
| Wasm compile                    |    28 ms |    28 ms |
| `createKernel` resolves         |  60.6 ms |  64.2 ms |
| `exec` of `cat /etc/os-release` | 257.8 ms | 274.6 ms |

Alpine's `poweroff` through `exec` returned exit 0. Debian's `poweroff` through a second `exec` raised `PtyError: ECONNRESET` (`kwtty: the session was lost before the program exited`). The CLI's scripted `poweroff` still exits 0. Treat `exec("poweroff")` as racy.

CLI wall time is one fresh Node process, including startup. `--no-net`. The Rust hello was mounted with `--mount` and ran as `/work/hello-unkernel`.

| Run                                              | Wall time | Peak RSS | Guest RAM flag | Result                                                                                 |
| ------------------------------------------------ | --------: | -------: | -------------: | -------------------------------------------------------------------------------------- |
| Base shell, first process, 1 s of scripted delay |   3.220 s |  167 MiB |        128 MiB | `Linux unkernel 7.3.4+ … aarch64`, exit 0                                              |
| Alpine cold, including the 3.9 MiB download      |   1.711 s |  209 MiB |        256 MiB | hello exit 0, Alpine 3.24.4, aarch64                                                   |
| Alpine warm                                      |   0.906 s |  190 MiB |        128 MiB | hello exit 0; guest log `reboot: Power down` at 0.586 s, and the input delay was 0.3 s |
| Debian cold, including the 74.2 MiB download     |   2.965 s |  243 MiB |        512 MiB | hello exit 0, Debian GNU/Linux 13 (trixie), `DEBIAN_VERSION_FULL=13.7`                 |
| Debian warm                                      |   1.308 s |  213 MiB |        256 MiB | hello exit 0; guest power-off at 0.856 s, input delay 0.5 s                            |

Host RSS stays near the guest RAM plus a few tens of megabytes. The kernel log's timestamps are not the host clock; the table's wall times are.

Headless Chrome 157, same package, Alpine over HTTP range requests, the Rust hello mounted from a `Uint8Array`:

| Page headers                            | `crossOriginIsolated` | JSPI     | `webgl2` context |   Ready | Hello          |
| --------------------------------------- | --------------------- | -------- | ---------------- | ------: | -------------- |
| COOP `same-origin`, COEP `require-corp` | true                  | function | non-null         | 61.6 ms | exit 0, pid 93 |
| neither header                          | false                 | function | non-null         | 55.1 ms | exit 0, pid 93 |

`checkSupport()` reported `ok` in both cases (`wasm`, `bigint`, `jspi`, `memory64`). One CPU on the page's thread does not need cross-origin isolation. Several CPUs, a worker with shared memory, and Undroid's Android boot do. Chrome also logged that automatic SwiftShader fallback is deprecated and named `--enable-unsafe-swiftshader`. A non-null `webgl2` context in this headless run is not evidence that virgl will paint a guest framebuffer.

`npx unkernel` (the package's `dist/cli.mjs`) is a practical smoke test: `--timeout`, `--input '{…}command\n'`, `--mount`, and an exit code (0 power off, 124 timeout, 253 panic, 254 wasm trap). It needs Node 24 or newer. It is useful as an opt-in check that an aarch64 musl binary starts. It is not a check of GTK, input, or layout. This spike does not add a CI job for it. GitHub-hosted runners would need Node 24, and the job would download the kernel and an image on every run.

Networking in the browser is off unless the page passes a backend. The browser cannot open TCP itself. unkernel's browser path uses a Wisp proxy; the default proxy accepts only known origins, so a leptoskit host would run its own. Node uses the host's sockets (`directBackend`). The playground page ships with networking off. There is no UDP beyond DHCP and DNS on the Wisp path, no IPv6, and no inbound connections to the guest. Persistence is an ext4 data disk in OPFS or IndexedDB. The playground page does not attach one, so a reload is a fresh Alpine. OPFS is origin-wide: a guest on `leptoskit.dev` would share that origin's storage with the rest of the site.

## Undroid, and what was not built

[Undroid](https://github.com/PycKamil/undroid) was created on 2 December 2026 at 06:57 UTC. At the time of this spike it had 14 stars and 2 forks, an MIT license on the page and scripts, and a git tree of about 290 KB. The commit this VM cloned (`af35b0a`, 2 December 2026, author Kamil Pyc) only points local boot at unkernel's published Alpine image. The repo depends on unkernel `0.3.0-261130-3ef745b` and wland `0.1.0-261125-0023837`. It does not contain `kernel.wasm`, `system.img`, or `vendor.img`. `npm run dev` prints those paths as missing. Its own README says the images are built, not committed, and that the first kernel build is about 30–40 minutes on 4 CPUs.

This VM has no Docker and no Podman. `/dev/kvm` exists, and this user is not in the kvm group. Undroid does not use KVM to run: the kernel is wasm and user space is emulated. KVM would matter for a normal Android emulator, which is the path already described in [preview-sandbox.md](preview-sandbox.md), not for Undroid.

The published `docker/kernel-build.Dockerfile` installs Zig and Node for aarch64 (`zig-aarch64-linux-0.16.0` and `node-*-linux-arm64`). That matches a Colima VM on an Apple Silicon Mac, which the README names. The Zig 0.16.0 aarch64 binary from that URL was downloaded here and does not run: `cannot execute binary file: Exec format error` (exit 126). The Dockerfile would unpack, and the kernel build would fail on this x86_64 host before it compiled anything, unless qemu-user were added and the Dockerfile were changed. That build was not started. RAM was already down to about 5 GiB free, which is tight for an LLVM wasm link plus multi-gigabyte Android images.

Upstream's own notes (not re-measured here) say the redistributable Waydroid images, after dropping 32-bit trees, are `system.img` 1,744 MiB (515 MiB gzip) and `vendor.img` 336 MiB (81 MiB gzip). The Android kernel is 10.75 MB (3.59 MB gzip). A pre-booted `/data` template is what makes the browser launcher appear in about 2 minutes; a blank `/data` did not reach the launcher in 20 minutes in their browser run, and took about 11 minutes under Node. A boot reads about 700 MB from the disks. Only arm64 APKs install. There are no Google apps. The Google system image is explicitly not redistributable, which is why they moved to Waydroid's LineageOS 20.

No APK was installed. There is no image to install one into. A leptoskit Android APK would be an arm64 build of the generated host (the Kotlin renderer, not the full Android widget backend). Nothing in this spike produced that APK, and the Linux VM has no Android SDK emulator session to compare it with.

## How this sits in the playground

The compiler playground (`/play/`) compiles `user.rs` in a network-less container and runs the Wasm bundle in an opaque iframe with `connect-src 'none'`. That boundary is the opposite of a Linux kernel with a disk and, if someone turns it on, a network.

`/play/linux/` is therefore its own document:

- The compiler page does not send `Cross-Origin-Embedder-Policy`. Its content-security policy still allows the compile service. A site test locks both of those.
- The Linux document's policy is `connect-src 'self'` only. It cannot call `play-api.leptoskit.dev`. The hosted broker also sends COOP `same-origin` and COEP `require-corp` on that document, which is what several CPUs need.
- A static host such as GitHub Pages will not send those isolation headers. The single-CPU shell still booted in Chrome 157 without them. The page says so.
- `crates/leptoskit_app/scripts/fetch-unkernel-playground.sh` downloads the pinned npm tarball and `alpine.erofs`, checks the sha256 values above, and writes `crates/leptoskit_app/web/linux-vendor/`. That directory is gitignored. `LEPTOSKIT_PLAY_LINUX=1` is what copies it into a site artifact. Without the variable, packaging deletes a leftover `play/linux/vendor` so a reused output directory cannot publish a GPL kernel by accident.

The page does not load the SDK until Boot is pressed. If the files are absent, the status line names the fetch script.

## Licensing

leptoskit is Unlicense. unkernel's repository is GPL-2.0-or-later except where a file says otherwise. The kernel patches and the shipped kernel are GPL-2.0-only (Linux's own terms). The JavaScript SDK and the upstream page are MIT. The npm package as published is `MIT AND GPL-2.0-only`.

Putting `unkernel.wasm` in this repository, or in the default site artifact, would mean distributing a GPL-2.0-only kernel beside public-domain code. The SDK being MIT does not relicense the kernel. Loading the kernel from a separate fetch, with the upstream `LICENSE` and `THIRD-PARTY.md` kept next to it, is the arrangement this spike uses. It is not a substitute for a decision about whether the playground origin should serve that kernel at all. Alpine and Debian keep their own licenses. Waydroid's LineageOS images are redistributable; a Google system image is not, and Undroid says so.

## Security

The compile sandbox assumes the preview cannot touch the network or the parent origin. A kernel in the page is JavaScript and WebAssembly on that origin. A bug in the wasm boundary, or a kernel the page loads from npm, can read that origin's storage. OPFS, IndexedDB, and any cookie on `leptoskit.dev` are in scope for the page's script even when the guest itself has no network.

Untrusted playground source must not be what gets compiled into a binary and executed here. The compile service already refuses request-supplied Cargo manifests because build scripts run arbitrary code. An aarch64 guest does not fix that. It adds a second place where code runs, with a real Linux kernel rather than a fuel-limited wasm interpreter.

If this were ever hosted, it would want its own origin, no cookies, no host mounts of the site, networking off by default, and no shared OPFS with the compiler or the docs. The draft page is same-origin because that is how the site is packaged. It is not a place to run a stranger's binary.

## HarmonyOS, Windows, iOS

HarmonyOS in this repository is an ArkUI host and an OpenHarmony SDK check, not an Android system image. Undroid boots LineageOS user space (bionic, ART, zygote) on a patched Linux kernel. OpenHarmony would need its own images, init, and kernel config. Nothing in Undroid starts that, and this spike did not find a published OpenHarmony rootfs for unkernel.

Windows and iOS are not a matter of waiting for a better kernel config. unkernel runs Linux and aarch64 ELF. There is no Darwin kernel and no Windows kernel in this stack. Wine inside Debian would not be the Win32 host leptoskit draws with, which is the same reason [preview-sandbox.md](preview-sandbox.md) refuses Wine as the Windows tile. UIKit cannot be executed here. Those two stay on Apple and Windows machines, or on a rented device farm, as that note already says.

A leptoskit Linux app is GTK 4, not Alpine's shell. Showing it would mean an aarch64 GTK build, Debian's GTK libraries, and unkernel's display path (framebuffer, or Wayland through wland, with guest GL on WebGL2). That is a different project from a shell that runs `uname`. The terminal backend is a smaller binary, and it still is not the GTK widgets.

## Recommendation

Do not fork Undroid, and do not make an in-browser Android tile a playground feature. The upstream project is hours old, its images are not in the repository, its kernel-build container is an aarch64 host, and the image set is about 2 GiB before the data disk. Tracking it means rebasing kernel patches onto each dated unkernel release. That is a second operating system to maintain, and it still would not be the leptoskit Android renderer unless someone also built and installed an arm64 APK of the generated host.

Do not replace the compiler playground with a Linux guest. The compiler's value is that it runs the same component tree the web target runs, quickly, with the network closed. Alpine does not show that tree.

The part that is actually useful is small, and it is not user-facing. `npx unkernel` on Node 24 can smoke-test a prebuilt aarch64 musl binary in under a second once the image is cached. That belongs as an optional local script, not as a required CI job and not as a Nix or devenv change. The fetch script in this spike is that opt-in, for the browser page. CI in this pull request does not download the kernel.

The smallest next step, if someone wants to go further, is one Debian guest with a display, running an already-cross-built GTK binary (even `gtk4-demo` before any leptoskit code). If that picture is not the Linux host's widgets, stop. Android waits until Undroid publishes reproducible images and a kernel build that runs on an x86_64 CI host. iOS and Windows stay out of this approach.

The playground link and `/play/linux/` are in this branch so the experiment can be clicked. They should stay a draft until there is a decision to host the GPL kernel on a separate origin. Shipping the link on `leptoskit.dev` without the assets only adds a page that says the kernel was not fetched.
