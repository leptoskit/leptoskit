{
  pkgs,
  lib,
  config,
  inputs,
  ...
}:

let
  currentDir = builtins.dirOf __curPos.file;
  xpkgs = inputs.xpkgs.packages.${pkgs.stdenv.hostPlatform.system};
  monochange = inputs.monochange.packages.${pkgs.stdenv.hostPlatform.system}.monochange;
  monostyle = inputs.monostyle.packages.${pkgs.stdenv.hostPlatform.system}.monostyle;
  # macOS 27 cannot load stripped proc-macro dylibs (rust-lang/rust#157750),
  # and cargo strips release build dependencies by default. .cargo/config.toml
  # keeps them unstripped for builds in this checkout, but `cargo install` of a
  # remote crate, which is how `cargo bin` installs the pinned tools, ignores
  # that file, so every script that can trigger such an install exports the
  # same setting. Remove both once the upstream issue is fixed.
  keepProcMacrosLoadable = "export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_STRIP=none";
  linuxWebdriver = pkgs.writeText "leptoskit-webdriver.json" (
    builtins.toJSON (
      lib.recursiveUpdate (builtins.fromJSON (builtins.readFile ./webdriver.json)) {
        "goog:chromeOptions".binary = lib.getExe pkgs.chromium;
      }
    )
  );
  hostRustTarget = lib.toUpper (
    builtins.replaceStrings [ "-" ] [ "_" ] pkgs.stdenv.hostPlatform.rust.rustcTarget
  );
  linuxBuildEnvironment = lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
    CC = "${pkgs.stdenv.cc}/bin/cc";
    CXX = "${pkgs.stdenv.cc}/bin/c++";
    "CARGO_TARGET_${hostRustTarget}_LINKER" = "${pkgs.stdenv.cc}/bin/cc";
    WASM_BINDGEN_TEST_WEBDRIVER_JSON = linuxWebdriver;
  };
in
{
  # The macOS frameworks come from the host Xcode toolchain (see `enterShell`);
  # the removed `darwin.apple_sdk_11_0` stub must not be pulled in implicitly.
  apple.sdk = null;

  packages =
    with pkgs;
    [
      binaryen
      cargo-binstall
      cargo-deny
      cargo-mutants
      cargo-nextest
      cargo-run-bin
      chromedriver
      curl
      dart
      deno
      dprint
      esbuild
      geckodriver
      gh
      git
      gitleaks
      go
      hyperfine
      jq
      jdk
      ktlint
      kotlin
      libiconv
      # The live relay's broker, for its tests and for running several
      # servers locally.
      nats-server
      nixfmt-rfc-style
      nodejs
      openssl
      python3
      restic
      rustup
      shfmt
      sql-formatter
      sqlite
      taplo
      unzip
      uv
      xpkgs.mbx
      xpkgs.mdt
      monochange
      monostyle
      xpkgs.swift-format
      zip
      zizmor
    ]
    ++ lib.optionals pkgs.stdenv.hostPlatform.isDarwin [
      pkgs.coreutils
      pkgs.swiftlint
    ]
    ++ lib.optionals pkgs.stdenv.hostPlatform.isLinux [
      # Keep the browser and chromedriver on the same nixpkgs revision.
      pkgs.chromium
      # cpal, behind the audio plugin, plays through ALSA.
      pkgs.alsa-lib
      pkgs.at-spi2-core
      pkgs.dbus
      pkgs.dejavu_fonts
      pkgs.gtk4
      pkgs.pkg-config
      pkgs.xdotool
      pkgs.xvfb-run
    ];

  env = linuxBuildEnvironment;

  enterShell = ''
    # Keep shell entry fast. Only bootstrap missing toolchains here; explicit
    # updates happen via install/update tasks instead of every shell.
    # Builds share one content-addressed cache across checkouts; `mbx` places
    # `target/` under `~/Library/Caches/mbx/targets`, so reclaim space with
    # `mbx gc`, never by deleting `target/`. CI keeps plain Cargo: rust-cache
    # restores `target/` itself and a managed target directory would defeat it.
    if [ -z "''${CI:-}" ]; then
      export PATH="${xpkgs.mbx}/libexec/mbx:$DEVENV_PROFILE/bin:$PATH"
    else
      export PATH="$DEVENV_PROFILE/bin:$PATH"
    fi
  ''
  + lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
    # The native Rive runtime links libstdc++. Nix's dynamic linker does not
    # search the host's /usr/lib, so expose the shell's libstdc++ at runtime
    # for `cargo nextest` and other nix-linked test binaries.
    # `setup:ci` strips this prefix from the path it writes for later steps:
    # those steps link with the runner's cc, and a nix libstdc++ first on
    # LD_LIBRARY_PATH loads nix libm, which needs a glibc symbol the runner
    # does not have (`GLIBC_ABI_DT_X86_64_PLT`).
    export LEPTOSKIT_NIX_LIBCXX="${pkgs.stdenv.cc.cc.lib}/lib"
    export LD_LIBRARY_PATH="$LEPTOSKIT_NIX_LIBCXX''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    # Commands that stay inside this shell still link libm from that prefix.
    # Host-target builds use Nix's loader so libm and libc are the same glibc.
    # The loader path is baked into the binary; Nix's libc must not go on
    # LD_LIBRARY_PATH, or every host program loads it and breaks.
    export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="''${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS:-} -C link-arg=-Wl,--dynamic-linker,${pkgs.glibc}/lib/ld-linux-x86-64.so.2 -C link-arg=-Wl,-rpath,${pkgs.glibc}/lib"
  ''
  + lib.optionalString pkgs.stdenv.hostPlatform.isDarwin ''
    # nix's clang wrapper links against its own bundled macOS SDK unless
    # `DEVELOPER_DIR` names another. That SDK lags the host and changes how
    # AppKit behaves for the binaries it links, so point it at Xcode, as CI does.
    xcode_developer_dir="$(/usr/bin/xcode-select --print-path 2>/dev/null || true)"
    if [ -d "$xcode_developer_dir/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk" ]; then
      export DEVELOPER_DIR="$xcode_developer_dir"
    else
      echo "warning: no Xcode macOS SDK at '$xcode_developer_dir'; native macOS builds use nix's older SDK. Run 'sudo xcode-select --switch /Applications/Xcode.app'." >&2
    fi
    unset xcode_developer_dir
    # The native Rive runtime uses C++. Pair Xcode's C++ compiler and libc++
    # with the selected Xcode SDK, as the native cross-build commands do.
    export CC="$(/usr/bin/xcrun --find clang)"
    export CXX="$(/usr/bin/xcrun --find clang++)"
  '';

  # disable dotenv since it breaks the variable interpolation supported by `direnv`
  dotenv.disableHint = true;

  tasks = {
    # Git keeps hooks in the common directory, so every worktree of this
    # repository runs the same hook scripts, but prek writes the absolute path
    # of the installing worktree's `.pre-commit-config.yaml` into them. The
    # last worktree to enter its shell then decides which configuration every
    # other worktree's commits and pushes run, checks and pinned tools
    # included. Git runs these hooks from the top of the working tree, so the
    # relative path upstream pre-commit writes resolves to each worktree's
    # own configuration.
    #
    # That configuration is a git-ignored link devenv writes on shell entry,
    # so a worktree that has never entered its shell has none. The hooks then
    # stop with the command that creates it, rather than letting prek fail
    # with a bare "config file not found" or skipping the checks.
    "git-hooks:per-worktree-config" = {
      exec = ''
        set -euo pipefail
        hooks="$(git rev-parse --path-format=absolute --git-common-dir)/hooks"
        for hook in "$hooks"/*; do
          [ -f "$hook" ] && grep -q '^# File generated by prek' "$hook" || continue
          pre_push=0
          if grep -q -- '--hook-type=pre-push' "$hook"; then
            pre_push=1
          fi
          relative="$(
            sed -E 's|--config="[^"]*"|--config=".pre-commit-config.yaml"|' "$hook" |
              awk -v pre_push="$pre_push" '
                BEGIN { pre_push = pre_push + 0 }
                /^# leptoskit: worktree configuration guard$/ { guarded = 1 }
                /^# leptoskit: pre-push input capture$/ { captured = 1 }
                /^exec "\$PREK"/ && !guarded {
                  print "# leptoskit: worktree configuration guard"
                  print "if [ ! -e .pre-commit-config.yaml ]; then"
                  print "    echo \"git hook: this worktree has no .pre-commit-config.yaml; run devenv shell -- true in $(pwd) once to generate it\" >&2"
                  print "    exit 1"
                  print "fi"
                  print ""
                }
                /^exec "\$PREK"/ && pre_push && !captured {
                  # prek skips the hook when local tracking refs already cover
                  # the pushed commits, and hands hooks only the first ref with
                  # commits. Keep the raw ref lines for the hook and prepend a
                  # synthetic committed ref so prek always runs the hook.
                  print "# leptoskit: pre-push input capture"
                  print "leptoskit_pre_push_input=\"$(mktemp \"''${TMPDIR:-/tmp}/leptoskit-pre-push-input.XXXXXX\")\" || {"
                  print "    echo \"git hook: cannot create a pre-push input file\" >&2"
                  print "    exit 1"
                  print "}"
                  print "cat >\"$leptoskit_pre_push_input\" || {"
                  print "    rm -f \"$leptoskit_pre_push_input\""
                  print "    echo \"git hook: cannot capture pre-push input\" >&2"
                  print "    exit 1"
                  print "}"
                  print "leptoskit_pre_push_stdin=\"$(mktemp \"''${TMPDIR:-/tmp}/leptoskit-pre-push-stdin.XXXXXX\")\" || {"
                  print "    rm -f \"$leptoskit_pre_push_input\""
                  print "    echo \"git hook: cannot create a pre-push stdin file\" >&2"
                  print "    exit 1"
                  print "}"
                  print "leptoskit_pre_push_seed=\"$(git rev-parse --verify --quiet HEAD^{commit} 2>/dev/null || true)\""
                  print "if [ -z \"$leptoskit_pre_push_seed\" ]; then"
                  print "    leptoskit_pre_push_seed=\"$(git rev-list --all -n 1 2>/dev/null || true)\""
                  print "fi"
                  print "if [ -z \"$leptoskit_pre_push_seed\" ]; then"
                  print "    rm -f \"$leptoskit_pre_push_input\" \"$leptoskit_pre_push_stdin\""
                  print "    echo \"git hook: cannot find a commit to run the pre-push hook\" >&2"
                  print "    exit 1"
                  print "fi"
                  print "{"
                  print "    printf \"refs/heads/leptoskit-pre-push %s refs/heads/leptoskit-pre-push %s\\n\" \"$leptoskit_pre_push_seed\" \"$leptoskit_pre_push_seed\""
                  print "    cat \"$leptoskit_pre_push_input\""
                  print "} >\"$leptoskit_pre_push_stdin\" || {"
                  print "    rm -f \"$leptoskit_pre_push_input\" \"$leptoskit_pre_push_stdin\""
                  print "    echo \"git hook: cannot prepare pre-push hook input\" >&2"
                  print "    exit 1"
                  print "}"
                  print "export LEPTOSKIT_PRE_PUSH_INPUT=\"$leptoskit_pre_push_input\""
                  captured = 1
                  sub(/^exec /, "")
                  print $0 " <\"$leptoskit_pre_push_stdin\""
                  print "leptoskit_pre_push_status=$?"
                  print "rm -f \"$leptoskit_pre_push_input\" \"$leptoskit_pre_push_stdin\""
                  print "exit \"$leptoskit_pre_push_status\""
                  next
                }
                { print }
              '
          )"
          # Compare before writing, so shells entering at the same time do not
          # rewrite the shared hooks for nothing.
          if [ "$relative" != "$(cat "$hook")" ]; then
            printf '%s\n' "$relative" >"$hook"
          fi
        done
      '';
      after = [ "devenv:git-hooks:install" ];
      before = [ "devenv:enterShell" ];
    };
  };

  git-hooks = {
    hooks = {
      "secrets:commit" = {
        enable = true;
        verbose = true;
        pass_filenames = false;
        name = "secrets";
        description = "Scan staged changes for leaked secrets with gitleaks.";
        entry = "${pkgs.gitleaks}/bin/gitleaks protect --staged --verbose --redact";
        stages = [ "pre-commit" ];
      };
      "lint:format" = {
        enable = true;
        verbose = true;
        pass_filenames = false;
        name = "lint:format";
        description = "Run workspace autofixes before commit and restage the results.";
        entry = "${config.env.DEVENV_PROFILE}/bin/fix:format";
        stages = [ "pre-commit" ];
      };
      "pre-push" = {
        enable = true;
        always_run = true;
        verbose = true;
        pass_filenames = false;
        name = "pre-push";
        description = "Scan pushed commits for secrets and check changed-file formatting.";
        entry = "${config.env.DEVENV_PROFILE}/bin/git-hooks:pre-push";
        stages = [ "pre-push" ];
      };
    };
  };

  scripts = {
    "leptoskit:dev" = {
      exec = ''
        set -euo pipefail
        cargo run --quiet --package leptoskit_cli --bin leptoskit -- "$@"
      '';
      description = "The dev build of the `leptoskit` executable";
      binary = "bash";
    };
    "leptoskit" = {
      exec = ''
        set -euo pipefail
        cargo run --quiet --release --package leptoskit_cli --bin leptoskit -- "$@"
      '';
      description = "The release build of the `leptoskit` executable";
      binary = "bash";
    };

    # The repository formats its Rust with its own formatter, built from
    # this checkout: the same command as `leptoskit format`, without
    # compiling the rest of the CLI. Fixtures and snapshots hold input that
    # is deliberately unformatted or compared byte for byte (trybuild's
    # tests/ui pin compiler output by line), and the
    # benchmark apps must match the base branch's for the self comparison.
    # The pinned toolchain is stable Rust, so its own rustfmt applies
    # `rustfmt.toml` without needing a separate nightly toolchain install.
    "leptoskit:format" = {
      exec = ''
        set -euo pipefail
        toolchain="$(sed -n 's/^channel = "\(.*\)"$/\1/p' "$(git rev-parse --show-toplevel)/rust-toolchain.toml")"
        cargo run --quiet --locked --package leptoskit_fmt --features cli --bin leptoskit-fmt -- \
          --toolchain "$toolchain" --exclude '**/fixtures/**' --exclude '**/snapshots/**' --exclude 'benchmarks/apps/**' --exclude '**/tests/ui/**' "$@"
      '';
      description = "Format Rust and the markup in `view!` macros with leptoskit_fmt.";
      binary = "bash";
    };

    # Wrappers around the `cargo bin` managed executables.
    # The wasm-bindgen tools run as the wasm32 cargo runner, including under
    # `cargo +nightly test`, which exports RUSTUP_TOOLCHAIN. cargo-run-bin keys
    # its cache by the active rustc, so drop that override to resolve the
    # binaries install:cargo:bin pinned instead of installing another copy
    # mid-test, without the setup step's GitHub token.
    "wasm-bindgen" = {
      exec = ''
        set -euo pipefail
        ${keepProcMacrosLoadable}
        env -u RUSTUP_TOOLCHAIN cargo bin wasm-bindgen "$@"
      '';
      description = "The `wasm-bindgen` executable";
      binary = "bash";
    };
    "wasm-bindgen-test-runner" = {
      exec = ''
        set -euo pipefail
        ${keepProcMacrosLoadable}
        env -u RUSTUP_TOOLCHAIN cargo bin wasm-bindgen-test-runner "$@"
      '';
      description = "The `wasm-bindgen-test-runner` executable";
      binary = "bash";
    };

    "install:all" = {
      exec = ''
        set -euo pipefail
        install:cargo:bin
        cargo fetch --locked
      '';
      description = "Install all pinned tools and fetch locked dependencies.";
      binary = "bash";
    };
    "install:cargo:bin" = {
      exec = ''
        set -euo pipefail
        ${keepProcMacrosLoadable}
        cargo bin --install
        # cargo-run-bin ignores its installer's exit status, so a failed
        # binstall (for example a timed-out release lookup, whose source
        # fallback cannot honour `--install-path`) would otherwise surface
        # later as "Process failed to start". Confirm every binary landed.
        rust_version="$(rustc --version | cut -d' ' -f2)"
        case "$rust_version" in *-nightly | *-dev) rust_version=nightly ;; esac
        bin_root="$(git rev-parse --show-toplevel)/.bin/rust-$rust_version"
        cargo metadata --no-deps --format-version 1 |
          jq -r '.metadata.bin | to_entries[] | .key as $package | .value.version as $version | (.value.bins // [$package])[] | "\($package) \($version) \(.)"' |
          while read -r package version bin; do
            if [ ! -x "$bin_root/$package/$version/bin/$bin" ]; then
              echo "cargo bin did not install $bin from $package $version" >&2
              exit 1
            fi
          done
      '';
      description = "Install cargo binaries locally.";
      binary = "bash";
    };
    "install:targets" = {
      exec = ''
        set -euo pipefail
        rustup target add wasm32-unknown-unknown wasm32-wasip1
      '';
      description = "Install the wasm compilation targets.";
      binary = "bash";
    };
    "benchmark:self" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        out_dir="''${LEPTOSKIT_BENCH_OUT:-$repo_root/target/benchmarks/self}"
        mkdir -p "$out_dir"
        deno run -A "$repo_root/benchmarks/scripts/self.ts" --out-dir "$out_dir"
        cat "$out_dir/comment.md"
      '';
      description = "Run the full base-vs-origin/main benchmark comparison and print the report.";
      binary = "bash";
    };
    "benchmark:runtime" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        deno run -A "$repo_root/benchmarks/scripts/runtime_bench.ts" "$@"
      '';
      description = "Run the browser runtime benchmark for one built dist (--app, --dist, --out).";
      binary = "bash";
    };
    "benchmark:build" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        deno run -A "$repo_root/benchmarks/scripts/build_bench.ts" "$@"
      '';
      description = "Run the build-speed benchmark (--tool name|fixture|command).";
      binary = "bash";
    };
    "benchmark:external" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        cargo build --release --package leptoskit_cli --bin leptoskit
        deno run -A "$repo_root/benchmarks/scripts/external.ts" \
          --cli "$repo_root/target/release/leptoskit" \
          --runtime-out "$repo_root/benchmarks/results/external-runtime.json" \
          --build-out "$repo_root/benchmarks/results/external-build.json" "$@"
      '';
      description = "Run every present framework benchmark into benchmarks/results/.";
      binary = "bash";
    };
    "benchmark:native" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        deno run -A "$repo_root/benchmarks/scripts/native_bench.ts" \
          --out "$repo_root/benchmarks/results/native-host.json" --subject native-host "$@"
      '';
      description = "Measure the view layer, the wasm runtime, and the QuickJS baseline on this host.";
      binary = "bash";
    };
    "benchmark:native:ios" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        udid="$(xcrun simctl list devices available | grep -m1 -oE '[0-9A-F-]{36}.*\(Booted\)' | grep -oE '[0-9A-F-]{36}' || true)"
        if [ -z "$udid" ]; then
          echo "boot an iOS simulator first (xcrun simctl boot <udid>)" >&2
          exit 1
        fi
        deno run -A "$repo_root/benchmarks/scripts/native_bench.ts" \
          --platform ios --device "$udid" \
          --out "$repo_root/benchmarks/results/native-ios.json" --subject native-ios "$@"
      '';
      description = "Measure the native, wasm, and JavaScript layers on the booted iOS simulator.";
      binary = "bash";
    };
    "benchmark:native:android" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        serial="''${1:-emulator-5554}"
        shift || true
        deno run -A "$repo_root/benchmarks/scripts/native_bench.ts" \
          --platform android --device "$serial" \
          --out "$repo_root/benchmarks/results/native-android.json" --subject native-android "$@"
      '';
      description = "Measure the native, wasm, and JavaScript layers on an Android device or emulator (serial as the first argument; --android-arch x86_64 for emulators).";
      binary = "bash";
    };
    "benchmark:screen:web" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        deno run -A "$repo_root/benchmarks/scripts/screen_web.ts" \
          --out "$repo_root/target/perf/web-head.json" --subject web "$@"
      '';
      description = "Measure the screen benchmark (ticker, cards, 10,000-item feed) in headless Chromium.";
      binary = "bash";
    };
    "benchmark:size" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        cargo build --release --package leptoskit_cli --bin leptoskit
        deno run -A "$repo_root/benchmarks/scripts/size_bench.ts" \
          --cli "$repo_root/target/release/leptoskit" \
          --out "$repo_root/benchmarks/results/sizes.json" --subject sizes "$@"
      '';
      description = "Measure what a minimal app weighs on web, macOS, iOS, and Android.";
      binary = "bash";
    };
    "benchmark:docs" = {
      exec = ''
        set -euo pipefail
        benchmark:native
        benchmark:size
        benchmark:external --docs
      '';
      description = "Rerun the external and native benchmarks and regenerate the docs tables.";
      binary = "bash";
    };
    "benchmark:arena" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        # Both scripts take --frameworks and --platforms; each ignores the
        # other's flags (--scenarios and --runs, --tiers).
        deno run -A "$repo_root/benchmarks/scripts/arena/run.ts" "$@"
        deno run -A "$repo_root/benchmarks/scripts/arena/size.ts" "$@"
        deno run -A "$repo_root/benchmarks/scripts/arena/docs.ts"
      '';
      description = "Run the arena (leptoskit against React Native, Lynx, and Flutter) on every reachable target and regenerate its docs tables.";
      binary = "bash";
    };
    "benchmark:arena:update" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        deno run -A "$repo_root/benchmarks/scripts/arena/update.ts"
        benchmark:arena "$@"
      '';
      description = "Move the arena to the latest stable React Native, Lynx, and Flutter releases, then rerun it.";
      binary = "bash";
    };
    "benchmark:arena:docs" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        deno run -A "$repo_root/benchmarks/scripts/arena/docs.ts" "$@"
      '';
      description = "Regenerate the arena tables in the benchmarks chapter from the committed results (--check to verify).";
      binary = "bash";
    };
    "benchmark:test" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        deno test "$repo_root/benchmarks/tests/"
      '';
      description = "Run the benchmark harness unit tests.";
      binary = "bash";
    };
    "update:deps" = {
      exec = ''
        set -euo pipefail
        cargo update
        devenv update
      '';
      description = "Update dependencies.";
      binary = "bash";
    };

    "build:all" = {
      exec = ''
        set -euo pipefail
        if [ -z "''${CI:-}" ]; then
          echo "Building project locally"
          cargo build --workspace --all-features
        else
          echo "Building in CI"
          cargo build --workspace --all-features --locked
        fi
      '';
      description = "Build all crates with all features activated.";
      binary = "bash";
    };
    "build:dist" = {
      exec = ''
        set -euo pipefail
        echo "Building with dist profile (LTO, codegen-units=1, strip)"
        cargo build --workspace --all-features --locked --profile dist
      '';
      description = "Build the release binary with the dist profile.";
      binary = "bash";
    };
    "build:example" = {
      exec = ''
        set -euo pipefail
        cargo run --release --package counter_example -- "$@"
      '';
      description = "Build and run the counter example: a headless native UI shipped as a code push release.";
      binary = "bash";
    };

    # The DevTools interface in devtools/, built for the web with this
    # checkout's CLI. The build lands in <out>/ui, where the hub serves it
    # with LEPTOSKIT_DEVTOOLS_UI=<out>/ui, beside the release archive
    # leptoskit-devtools-<version>.tar.gz and its SHA-256, which the release
    # workflow uploads and compiles into the CLI. <out> defaults to
    # target/devtools.
    "devtools:build" = {
      exec = ''
        set -euo pipefail
        root="$(git rev-parse --show-toplevel)"
        out="$(realpath -m "''${1:-$root/target/devtools}")"
        metadata="$(cargo metadata --no-deps --format-version 1 --manifest-path "$root/Cargo.toml")"
        version="$(jq -r '.packages[] | select(.name == "leptoskit_cli") | .version' <<<"$metadata")"
        target="$(jq -r .target_directory <<<"$metadata")"
        cargo build --quiet --locked --manifest-path "$root/Cargo.toml" --package leptoskit_cli --bin leptoskit
        rm -rf "$root/devtools/dist" "$out/ui"
        (cd "$root/devtools" && "$target/debug/leptoskit" build --platform web --release)
        mkdir -p "$out"
        cp -R "$root/devtools/dist" "$out/ui"
        archive="$out/leptoskit-devtools-$version.tar.gz"
        # The same files always make the same archive, so its hash is stable.
        tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 -C "$out/ui" -cf - . | gzip -n -9 >"$archive"
        sha256sum "$archive" | cut -d' ' -f1 >"$archive.sha256"
        echo "built the DevTools interface into $out/ui"
        echo "serve it with: LEPTOSKIT_DEVTOOLS_UI=$out/ui leptoskit dev"
        echo "archive: $archive (sha256 $(cat "$archive.sha256"))"
      '';
      description = "Build the DevTools interface and its release archive.";
      binary = "bash";
    };

    "test:all" = {
      exec = ''
        set -euo pipefail
        test:cargo
        test:sdk
        test:projects
        test:harmonyos
        test:docs
        deno test crates/leptoskit_rive/tests/lifecycle.mjs
        deno test crates/leptoskit_app/tests/landing.mjs
        deno test --allow-read docs/site/tests/play_frame.mjs
      '';
      description = "Run all tests.";
      binary = "bash";
    };
    "test:sdk" = {
      exec = ''
        exec bash "${currentDir}/setup/scripts/sdk-acceptance.sh"
      '';
      description = "Run every generated SDK against the live server; missing tools fail.";
      binary = "bash";
    };
    "test:projects" = {
      exec = ''
        exec bash "${currentDir}/setup/scripts/project-acceptance.sh"
      '';
      description = "Run required generated DB, auth and universal app journeys without toolchain skips.";
      binary = "bash";
    };
    "test:cargo" = {
      exec = ''
        set -euo pipefail
        # Restored compiled outputs do not imply that registry archives are
        # cached. trybuild resolves its fixture workspaces offline, so prepare
        # the locked host dependencies before starting any tests.
        test_host="$(rustc -vV | sed -n 's/^host: //p')"
        test -n "$test_host"
        cargo fetch --locked --target "$test_host"
        # file_routes and the DevTools interface are their own workspaces (the
        # scaffold's shape), so their suites run through their manifest paths
        # next to the repository's.
        displayed="${currentDir}/setup/scripts/run_displayed.sh"
        # Always isolate Linux runs. A host DISPLAY without a runtime directory
        # makes AT-SPI use a shared cache socket, and pixel checks then see a
        # window that never paints.
        if [ "$(uname -s)" = Linux ]; then
          bash "$displayed" cargo nextest run --workspace --all-features
          bash "$displayed" cargo nextest run --manifest-path examples/file_routes/Cargo.toml
          cargo nextest run --manifest-path examples/dev_client/Cargo.toml
          test:wire
          exec cargo nextest run --manifest-path devtools/Cargo.toml
        fi
        cargo nextest run --workspace --all-features
        cargo nextest run --manifest-path examples/file_routes/Cargo.toml
        cargo nextest run --manifest-path examples/dev_client/Cargo.toml
        cargo nextest run --manifest-path devtools/Cargo.toml
        test:wire
      '';
      description = "Run cargo tests with nextest.";
      binary = "bash";
    };

    "test:wire" = {
      exec = ''
        set -euo pipefail
        # Apps that use Solana's clients build serde_json with
        # `arbitrary_precision`, which turns a buffered number with a
        # fraction into a map. The guest-to-host wire must read the same
        # with it as without.
        cargo nextest run -p leptoskit_native --features guest,rive,serde_json/arbitrary_precision \
          -E 'test(/wire_tests/)'
        cargo nextest run -p leptoskit_wasm --features serde_json/arbitrary_precision
      '';
      description = "Run the native wire's tests under serde_json's arbitrary_precision.";
      binary = "bash";
    };

    "check:examples" = {
      exec = ''
        set -euo pipefail
        (cd examples/file_routes && cargo run --locked --manifest-path ../../Cargo.toml \
          --package leptoskit_cli --bin leptoskit -- routes --check)
        cargo test --manifest-path examples/file_routes/Cargo.toml \
          --test routes --test navigation --test pages
        cargo test --manifest-path examples/file_routes/Cargo.toml --doc
        (cd examples/dev_client && cargo run --locked --manifest-path ../../Cargo.toml \
          --package leptoskit_cli --bin leptoskit -- routes --check)
        cargo test --manifest-path examples/dev_client/Cargo.toml
        # Huddle: its web client through the CLI, its screens, and two people
        # against its server.
        (cd examples/huddle && cargo run --locked --manifest-path ../../Cargo.toml \
          --package leptoskit_cli --bin leptoskit -- build --platform web)
        cargo test --locked --package huddle_app --package huddle --package huddle_api
      '';
      description = "Check the examples: generated routes current and screens green.";
      binary = "bash";
    };

    "test:harmonyos" = {
      exec = ''
        set -euo pipefail
        deno test --config crates/leptoskit_platform_harmonyos/templates/deno.json \
          crates/leptoskit_platform_harmonyos/templates/scene_test.ts \
          crates/leptoskit_platform_harmonyos/templates/plugins_test.ts
        deno test --config crates/leptoskit_plugin_posture/harmonyos/deno.json \
          crates/leptoskit_plugin_posture/harmonyos/posture_test.ts
        deno test --config crates/leptoskit_plugin_health/harmonyos/deno.json \
          crates/leptoskit_plugin_health/harmonyos/health_test.ts
        deno test --config crates/leptoskit_plugin_localization/harmonyos/deno.json \
          crates/leptoskit_plugin_localization/harmonyos/localization_test.ts
        deno test --config crates/leptoskit_plugin_accessibility/harmonyos/deno.json \
          crates/leptoskit_plugin_accessibility/harmonyos/accessibility_test.ts
      '';
      description = "Check HarmonyOS render mutations, ArkTS plugin dispatch, and ArkTS plugins (no device SDK required).";
      binary = "bash";
    };
    "test:harmonyos:sdk" = {
      exec = ''
        set -euo pipefail
        cargo test --locked -p leptoskit_cli --test harmonyos_sdk -- --ignored --nocapture
      '';
      description = "Build both HarmonyOS ABIs and their instrumentation HAPs with the public SDK (requires OHOS_SDK_HOME, HVIGORW, and LEPTOSKIT_HYPIUM).";
      binary = "bash";
    };
    "test:harmonyos:plugins" = {
      exec = ''
        set -euo pipefail
        bash setup/scripts/harmonyos_plugins_build.sh
      '';
      description = "Build every plugin crate for arm64 HarmonyOS with the public SDK (requires OHOS_SDK_HOME and the aarch64-unknown-linux-ohos target).";
      binary = "bash";
    };
    "test:mutants" = {
      exec = ''
        set -euo pipefail
        if [ "$#" -eq 0 ]; then
          set -- changed
        fi
        exec cargo run --locked --quiet -p mutation_testing -- "$@"
      '';
      description = "Change the code a little at a time and name the changes that no test notices: this branch's code, or `package <name>`.";
      binary = "bash";
    };
    "test:widgets:gtk" = {
      exec = ''
        set -euo pipefail
        echo "The GTK window journeys are not in the tree."
      '';
      description = "The GTK window journeys are not in the tree.";
      binary = "bash";
    };
    "test:docs" = {
      exec = ''
        set -euo pipefail
        cargo test --doc --workspace --all-features
      '';
      description = "Run documentation tests.";
      binary = "bash";
    };
    "test:browser" = {
      exec = ''
        set -euo pipefail
        # The runner's Chrome and this chromedriver disagree on the major
        # version. The json names a Chrome built for this chromedriver.
        export WASM_BINDGEN_TEST_WEBDRIVER_JSON="$(bash "$DEVENV_ROOT/setup/scripts/chrome_for_tests.sh")"
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --target wasm32-unknown-unknown --package leptoskit_testing_library
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --target wasm32-unknown-unknown --package leptoskit_query
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --target wasm32-unknown-unknown --package auth_pages_example --features web --test browser
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --target wasm32-unknown-unknown --package leptoskit_web --features csr --lib
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --target wasm32-unknown-unknown --package leptoskit_use --features local-storage --test web_storage --test web_storage_worker
        # Games need a GPU, which the shared settings turn off. Without one every
        # test here is skipped.
        test_browser_games="$(mktemp)"
        jq '."goog:chromeOptions".args |= (. - ["--disable-gpu"]
          + ["--enable-unsafe-webgpu", "--enable-unsafe-swiftshader"])' \
          "$WASM_BINDGEN_TEST_WEBDRIVER_JSON" > "$test_browser_games"
        WASM_BINDGEN_TEST_WEBDRIVER_JSON="$test_browser_games" \
          CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --target wasm32-unknown-unknown --package leptoskit_game --features web --test browser
        rm -f "$test_browser_games"
        test:rive
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --target wasm32-unknown-unknown --package leptoskit_use --features web,clock --test web --test web_worker --test web_clock
        # Named core and optional positional batches use different transports.
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --target wasm32-unknown-unknown --package leptoskit_analytics --features web,derive --test web --test web_pageviews
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --target wasm32-unknown-unknown --package leptoskit_analytics --features web,derive,typed --test web --test web_pageviews
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --target wasm32-unknown-unknown --package leptoskit_notifications --no-default-features --features browser --test browser
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --target wasm32-unknown-unknown --package gallery --features web --test web
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --target wasm32-unknown-unknown --manifest-path examples/file_routes/Cargo.toml \
          --features web --test web_browser
      '';
      description = "Run the leptoskit_web and shared-component browser suites with chromedriver.";
      binary = "bash";
    };
    "test:rive" = {
      exec = ''
        set -euo pipefail
        cargo test --locked --package leptoskit_rive --package leptoskit_native \
          --package leptoskit_wasm --package leptoskit_bridge_ffi \
          --features leptoskit_rive/native,leptoskit_rive/serde,leptoskit_native/rive,leptoskit_native/serde,leptoskit_wasm/rive,leptoskit_bridge_ffi/app \
          --lib --test native --test asset --test rive
        deno test crates/leptoskit_rive/tests/lifecycle.mjs
        export WASM_BINDGEN_TEST_WEBDRIVER_JSON="$(bash "$DEVENV_ROOT/setup/scripts/chrome_for_tests.sh")"
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --locked --target wasm32-unknown-unknown --package leptoskit_rive --features web --test browser
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --locked --target wasm32-unknown-unknown --package leptoskit_web --features csr,rive --lib
      '';
      description = "Check native Rive pixels, retained widgets, lifecycle policies, and offline browser playback.";
      binary = "bash";
    };
    "coverage:use" = {
      exec = ''
        set -euo pipefail
        mkdir -p target/coverage
        # Dependencies have the workspace coverage gate; this 100% gate
        # measures leptoskit_use itself, including after native adds Rive.
        cargo llvm-cov --package leptoskit_use --all-features --tests \
          --ignore-filename-regex '/tests/|/crates/leptoskit_(native|yoga|bridge|plugin_posture|rive)/' --fail-under-lines 100 \
          --lcov --output-path target/coverage/leptoskit-use.lcov
      '';
      description = "Enforce complete line coverage for cross-platform use primitives.";
      binary = "bash";
    };
    "coverage:use:browser" = {
      exec = ''
        set -euo pipefail
        export WASM_BINDGEN_TEST_WEBDRIVER_JSON="$(bash "$DEVENV_ROOT/setup/scripts/chrome_for_tests.sh")"
        task_browser_root="$(git rev-parse --show-toplevel)"
        # wasm-bindgen-test 0.3.79 pins minicov 0.3.8, the LLVM 22 profiling
        # runtime (raw profile v10). LLVM 23 nightlies emit v11 profile data it
        # cannot write, so keep this toolchain on LLVM 22 until that pin moves.
        task_browser_toolchain=nightly-2026-05-08
        task_browser_output="$task_browser_root/target/coverage/use-browser"
        mkdir -p "$task_browser_output"
        rm -f "$task_browser_output"/*.profraw
        rustup toolchain install "$task_browser_toolchain" --profile minimal \
          --component llvm-tools-preview --target wasm32-unknown-unknown

        export CARGO_TARGET_DIR="$task_browser_root/target/use-browser-coverage"
        export RUSTFLAGS="''${RUSTFLAGS:-} --cfg wasm_bindgen_unstable_test_coverage"
        # wasm-bindgen-test-runner >= 0.2.107 reads LLVM_PROFILE_FILE, as Rust
        # test coverage does (%m: module, %p: process; one runner per test).
        export LLVM_PROFILE_FILE="$task_browser_output/leptoskit_use_%m_%p.profraw"
        # Scope instrumentation to this crate. Some dependencies build auxiliary
        # wasm modules which cannot link a coverage runtime.
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          PATH="${pkgs.llvmPackages.clang-unwrapped}/bin:$PATH" \
          cargo +"$task_browser_toolchain" -Zprofile-rustflags \
          --config 'profile.dev.package.leptoskit_use.rustflags=["-Cinstrument-coverage","-Zno-profiler-runtime","--emit=llvm-ir"]' \
          test --locked --package leptoskit_use --features local-storage \
          --target wasm32-unknown-unknown --test web_storage --test web_storage_worker \
          --message-format=json > "$task_browser_output/build.log"

        task_browser_binary="$(jq -Rr 'fromjson? | select(.reason == "compiler-artifact" and .target.name == "web_storage" and .executable != null) | .executable' "$task_browser_output/build.log")"
        task_worker_binary="$(jq -Rr 'fromjson? | select(.reason == "compiler-artifact" and .target.name == "web_storage_worker" and .executable != null) | .executable' "$task_browser_output/build.log")"
        test -n "$task_browser_binary"
        test -n "$task_worker_binary"
        task_browser_sysroot="$(rustc +"$task_browser_toolchain" --print sysroot)"
        task_browser_host="$(rustc +"$task_browser_toolchain" -vV | sed -n 's/^host: //p')"
        task_browser_llvm="$task_browser_sysroot/lib/rustlib/$task_browser_host/bin"
        "$task_browser_llvm/llvm-profdata" merge -sparse "$task_browser_output"/*.profraw \
          -o "$task_browser_output/coverage.profdata"
        task_browser_source="$task_browser_root/crates/leptoskit_use/src/persistent/web.rs"
        "$task_browser_llvm/llvm-cov" export "$task_browser_binary" \
          --object "$task_worker_binary" --instr-profile "$task_browser_output/coverage.profdata" \
          "$task_browser_source" > "$task_browser_output/coverage.json"
        jq -e '.data[0].totals.lines | .count > 0 and .covered == .count' "$task_browser_output/coverage.json"
        "$task_browser_llvm/llvm-cov" report "$task_browser_binary" \
          --object "$task_worker_binary" --instr-profile "$task_browser_output/coverage.profdata" \
          "$task_browser_source"
        "$task_browser_llvm/llvm-cov" export "$task_browser_binary" --format=lcov \
          --object "$task_worker_binary" --instr-profile "$task_browser_output/coverage.profdata" \
          "$task_browser_source" > "$task_browser_root/target/coverage/leptoskit-use-browser.lcov"
      '';
      description = "Enforce complete browser storage coverage in Chrome and a worker.";
      binary = "bash";
    };
    # The browser suites, instrumented, so code that only runs in a browser
    # (leptoskit_testing_library, the web adapter, browser storage) counts
    # toward the coverage gate. It uses coverage:use:browser's pinned nightly
    # and writes repository-relative paths, because the gate runs elsewhere.
    "coverage:browser" = {
      exec = ''
        set -euo pipefail
        export WASM_BINDGEN_TEST_WEBDRIVER_JSON="$(bash "$DEVENV_ROOT/setup/scripts/chrome_for_tests.sh")"
        root="$(git rev-parse --show-toplevel)"
        # See coverage:use:browser: minicov 0.3.8 writes LLVM 22 profiles.
        toolchain=nightly-2026-05-08
        output="$root/target/coverage/browser"
        rm -rf "$output"
        mkdir -p "$output"
        rustup toolchain install "$toolchain" --profile minimal \
          --component llvm-tools-preview --target wasm32-unknown-unknown

        export CARGO_TARGET_DIR="$root/target/browser-coverage"
        export RUSTFLAGS="''${RUSTFLAGS:-} --cfg wasm_bindgen_unstable_test_coverage"
        export LLVM_PROFILE_FILE="$output/%m_%p.profraw"
        export CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver"
        export PATH="${pkgs.llvmPackages.clang-unwrapped}/bin:$PATH"
        # Instrument only the workspace libraries under test: some dependencies
        # build auxiliary wasm modules that cannot link a coverage runtime.
        # Only wasm-bindgen-test harnesses supply that runtime, so no package
        # whose tests also build binaries can run here: cargo builds the
        # gallery's gallery, gallery-tui, and gallery-ios for its tests, and
        # they fail to link against an instrumented leptoskit_native
        # (`__llvm_profile_runtime`). The gallery suite runs uninstrumented in
        # test:browser; leptoskit_native's own suite measures the web adapter.
        instrument=()
        for package in leptoskit_testing_library leptoskit_web leptoskit_native leptoskit_use leptoskit_rive auth_pages_example huddle_app leptoskit_auth; do
          flags='["-Cinstrument-coverage","-Zno-profiler-runtime","--emit=llvm-ir"]'
          if [ "$package" = huddle_app ]; then
            # Cargo also emits this dependency's standalone cdylib. It is
            # never executed here and has no test profiler runtime; the
            # actual wasm-bindgen test links the instrumented rlib strictly
            # against its own coverage runtime.
            flags="[\"-Cinstrument-coverage\",\"-Zno-profiler-runtime\",\"--emit=llvm-ir\",\"-Clink-arg=--allow-undefined-file=$root/setup/coverage_gate/wasm-runtime-symbols.txt\"]"
          fi
          instrument+=(--config "profile.dev.package.$package.rustflags=$flags")
        done
        # Build first to collect the test modules from cargo's JSON messages
        # (compiler errors still print readably), then run the same build with
        # the tests' output on screen.
        suite() {
          cargo +"$toolchain" -Zprofile-rustflags "''${instrument[@]}" test --locked \
            --target wasm32-unknown-unknown --no-run --message-format=json-render-diagnostics "$@" >>"$output/build.log"
          cargo +"$toolchain" -Zprofile-rustflags "''${instrument[@]}" test --locked \
            --target wasm32-unknown-unknown "$@"
        }
        suite --package leptoskit_testing_library --test screen
        suite --package leptoskit_web --features csr --lib
        suite --package leptoskit_web --features csr,rive --lib
        suite --package leptoskit_use --features local-storage --test web_storage --test web_storage_worker
        suite --package leptoskit_rive --features web --test browser
        suite --package auth_pages_example --features web --test browser

        mapfile -t objects < <(
          jq -Rr 'fromjson? | select(.reason == "compiler-artifact" and .profile.test and .executable != null) | .executable' \
            "$output/build.log" | sort -u
        )
        test "''${#objects[@]}" -gt 0
        sysroot="$(rustc +"$toolchain" --print sysroot)"
        host="$(rustc +"$toolchain" -vV | sed -n 's/^host: //p')"
        llvm="$sysroot/lib/rustlib/$host/bin"
        # An unmatched glob stays literal, so a run that wrote no profile fails
        # here rather than reporting nothing.
        "$llvm/llvm-profdata" merge -sparse "$output"/*.profraw -o "$output/coverage.profdata"
        more_objects=()
        for object in "''${objects[@]:1}"; do
          more_objects+=(--object "$object")
        done
        "$llvm/llvm-cov" export --format=lcov --instr-profile "$output/coverage.profdata" \
          "''${objects[0]}" "''${more_objects[@]}" \
          --ignore-filename-regex '(\.cargo/(registry|git)/|/rustc/|\.rustup/)' |
          sed "s|^SF:$root/|SF:|" >"$output/lcov.info"
        grep -q '^SF:[^/]' "$output/lcov.info"
        echo "wrote $output/lcov.info ($(grep -c '^SF:' "$output/lcov.info") files from ''${#objects[@]} test modules)"
      '';
      description = "Measure the browser suites' coverage for the coverage gate.";
      binary = "bash";
    };
    "coverage:all" = {
      exec = ''
        set -euo pipefail
        mkdir -p target/coverage
        cargo llvm-cov clean --workspace
        cargo llvm-cov nextest --workspace --all-features --lib --tests --no-report
        # coverage_gate decides what counts; only toolchain and dependency
        # sources are dropped here, so the example apps stay in the report.
        cargo llvm-cov report --lcov --output-path target/coverage/lcov.info \
          --no-default-ignore-filename-regex \
          --ignore-filename-regex '(\.cargo/(registry|git)/|/rustc/|\.rustup/)'
        coverage:gate "$@"
      '';
      description = "Run workspace coverage and hold it to the coverage gate (pass `--base origin/main` to gate the patch).";
      binary = "bash";
    };
    # The floor is measured by the Linux `coverage` CI job; a local run on
    # another OS compiles a different set of platform modules, so its total
    # differs.
    "coverage:gate" = {
      exec = ''
        set -euo pipefail
        cargo run --locked --quiet -p coverage_gate -- \
          --lcov target/coverage/lcov.info --floor setup/coverage_gate/floor.txt "$@"
      '';
      description = "Check target/coverage/lcov.info against the coverage floor (`--write-floor` raises it).";
      binary = "bash";
    };

    "snapshot:accept" = {
      exec = ''
        set -euo pipefail
        cargo insta accept --workspace --all-features
      '';
      description = "Accept all pending insta snapshots.";
      binary = "bash";
    };
    "snapshot:review" = {
      exec = ''
        set -euo pipefail
        cargo insta review --workspace --all-features
      '';
      description = "Review pending insta snapshots interactively.";
      binary = "bash";
    };

    "fix:all" = {
      exec = ''
        set -euo pipefail
        fix:clippy
        fix:format
      '';
      description = "Fix all autofixable problems.";
      binary = "bash";
    };
    "fix:format" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        cd "$repo_root"
        # Addressed absolutely: the pre-commit hook runs this outside
        # `devenv shell`, where the profile bin dir is not on PATH.
        ${currentDir}/.devenv/profile/bin/leptoskit:format
        ${currentDir}/.devenv/profile/bin/docs:update
        dprint fmt --config "$repo_root/dprint.json"
      '';
      description = "Format Rust with leptoskit_fmt and everything else with dprint.";
      binary = "bash";
    };
    "fix:clippy" = {
      exec = ''
        set -euo pipefail
        cargo clippy --workspace --fix --allow-dirty --allow-staged --all-features --all-targets
        cargo clippy --manifest-path examples/file_routes/Cargo.toml --fix --allow-dirty \
          --allow-staged --all-targets
      '';
      description = "Fix clippy lints for rust.";
      binary = "bash";
    };

    "lint:all" = {
      exec = ''
        set -euo pipefail

        run_step() {
          local name="$1"
          shift
          echo "Currently running: $name"
          "$@"
        }

        run_step "lint:clippy" lint:clippy
        run_step "lint:clippy:wasm" lint:clippy:wasm
        run_step "lint:monostyle" lint:monostyle
        run_step "lint:images" lint:images
        run_step "lint:leptoskit" lint:leptoskit
        run_step "lint:docs" lint:docs
        run_step "lint:format" lint:format
        run_step "lint:kotlin" lint:kotlin
        ${lib.optionalString pkgs.stdenv.hostPlatform.isDarwin ''
          run_step "lint:swift" lint:swift
        ''}
        run_step "lint:releases" lint:releases
        run_step "schema:check" schema:check
        run_step "deny:check" deny:check
      '';
      description = "Run all checks.";
      binary = "bash";
    };
    # The pre-push hook only runs fast checks. The rest of the suite lives in
    # CI on pull requests; run `lint:push` by hand for the full local suite.
    "git-hooks:pre-push" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        cd "$repo_root"
        export PATH="${currentDir}/.devenv/profile/bin:$PATH"

        work_dir="$(mktemp -d "''${TMPDIR:-/tmp}/leptoskit-pre-push.XXXXXX")"
        cleanup() {
          rm -rf -- "$work_dir"
        }
        trap cleanup EXIT

        fail() {
          echo "pre-push hook: $*" >&2
          exit 1
        }

        is_zero_sha() {
          case "$1" in
          "" | *[!0]*) return 1 ;;
          esac
        }

        is_sha() {
          case "$1" in
          "" | *[!0-9a-f]*) return 1 ;;
          esac
          [ "''${#1}" -eq 40 ] || [ "''${#1}" -eq 64 ]
        }

        push_url="''${2:-''${PRE_COMMIT_REMOTE_URL:-}}"

        ref_lines=()
        read_ref_lines() {
          local line
          while IFS= read -r line || [ -n "$line" ]; do
            [ -n "$line" ] && ref_lines+=("$line")
          done
        }
        if [ -n "''${LEPTOSKIT_PRE_PUSH_INPUT:-}" ]; then
          [ -r "$LEPTOSKIT_PRE_PUSH_INPUT" ] || fail "cannot read $LEPTOSKIT_PRE_PUSH_INPUT"
          read_ref_lines <"$LEPTOSKIT_PRE_PUSH_INPUT"
        elif [ ! -t 0 ]; then
          read_ref_lines
        fi

        if [ "''${#ref_lines[@]}" -eq 0 ] && [ -z "''${LEPTOSKIT_PRE_PUSH_INPUT:-}" ]; then
          env_local_sha="''${PRE_COMMIT_SOURCE:-''${PRE_COMMIT_TO_REF:-}}"
          if [ -n "$env_local_sha" ]; then
            env_from_ref="''${PRE_COMMIT_FROM_REF:-''${PRE_COMMIT_ORIGIN:-}}"
            ref_lines+=("''${PRE_COMMIT_LOCAL_BRANCH:-HEAD} $env_local_sha ''${PRE_COMMIT_REMOTE_BRANCH:-refs/heads/unknown} ''${env_from_ref:-0000000000000000000000000000000000000000}")
          fi
        fi

        if [ "''${#ref_lines[@]}" -eq 0 ]; then
          fail "no pushed refs were provided; refusing to guess what is pushed."
        fi

        destination_oids=()
        destination_checked=0
        query_destination() {
          [ "$destination_checked" -eq 0 ] || return 0
          destination_checked=1
          [ -n "$push_url" ] || return 0
          destination_oids=()
          local candidates="$work_dir/destination-candidates"
          : >"$candidates" || return 0
          if ! GIT_TERMINAL_PROMPT=0 \
            GIT_ASKPASS=${pkgs.coreutils}/bin/true \
            SSH_ASKPASS=${pkgs.coreutils}/bin/true \
            SSH_ASKPASS_REQUIRE=never \
            GIT_SSH_COMMAND="''${GIT_SSH_COMMAND:-ssh} -oBatchMode=yes" \
            ${pkgs.coreutils}/bin/timeout 10s git ls-remote --symref -- "$push_url" 2>/dev/null |
            {
              local bad=0 default_ref=""
              local -a priority_oids=() sample_oids=()
              local -A priority_seen=() sample_seen=()
              local oid="" ref="" extra=""
              while IFS=$'\t' read -r oid ref extra || [ -n "''${oid:-}" ]; do
                if [ -z "$oid" ] && [ -z "$ref" ] && [ -z "$extra" ]; then
                  continue
                fi
                case "$oid" in
                "ref: "*)
                  if [ "$ref" != "HEAD" ] || [ -n "$extra" ]; then
                    bad=1
                    continue
                  fi
                  default_ref="''${oid#ref: }"
                  case "$default_ref" in
                  refs/*) ;;
                  *) bad=1 ;;
                  esac
                  continue
                  ;;
                esac
                if [ -n "$extra" ] || ! is_sha "$oid" || [ -z "$ref" ]; then
                  bad=1
                  continue
                fi
                case "$ref" in
                HEAD|refs/*) ;;
                *)
                  bad=1
                  continue
                  ;;
                esac
                if [ "$ref" = "HEAD" ] || [ "$ref" = "refs/heads/main" ] || [ "$ref" = "refs/heads/master" ] ||
                  { [ -n "$default_ref" ] && [ "$ref" = "$default_ref" ]; }; then
                  if [ -z "''${priority_seen[$oid]:-}" ]; then
                    priority_seen[$oid]=1
                    priority_oids+=("$oid")
                  fi
                elif [ "''${#sample_oids[@]}" -lt 1024 ] && [ -z "''${sample_seen[$oid]:-}" ]; then
                  sample_seen[$oid]=1
                  sample_oids+=("$oid")
                fi
              done
              [ "$bad" -eq 0 ] || exit 2
              if [ "''${#priority_oids[@]}" -gt 0 ]; then
                printf '%s\n' "''${priority_oids[@]}"
              fi
              if [ "''${#sample_oids[@]}" -gt 0 ]; then
                printf '%s\n' "''${sample_oids[@]}"
              fi
            } >"$candidates"; then
            return 0
          fi
          local checked="$work_dir/destination-checked"
          if ! git cat-file --batch-check='%(objectname) %(objecttype)' <"$candidates" >"$checked" 2>/dev/null; then
            return 0
          fi
          local checked_oid="" checked_type="" checked_extra=""
          local -A seen=()
          while read -r checked_oid checked_type checked_extra; do
            [ -n "$checked_oid" ] || continue
            if ! is_sha "$checked_oid" || [ "$checked_type" != "commit" ] || [ -n "$checked_extra" ]; then
              continue
            fi
            if [ -z "''${seen[$checked_oid]:-}" ]; then
              seen[$checked_oid]=1
              destination_oids+=("$checked_oid")
              [ "''${#destination_oids[@]}" -lt 1024 ] || break
            fi
          done <"$checked"
        }

        spec_commits=()
        spec_bases=()
        ranges=()
        declare -A seen_range=()
        for line in "''${ref_lines[@]}"; do
          local_ref=""
          local_sha=""
          remote_ref=""
          remote_sha=""
          extra=""
          read -r local_ref local_sha remote_ref remote_sha extra <<<"$line" || true
          if [ -z "$local_ref" ] || [ -z "$local_sha" ] || [ -z "$remote_ref" ] || [ -z "$remote_sha" ] || [ -n "$extra" ]; then
            fail "malformed pre-push input: $line"
          fi
          if ! is_sha "$local_sha" || ! is_sha "$remote_sha"; then
            fail "invalid object name in pre-push input: $line"
          fi
          if is_zero_sha "$local_sha"; then
            continue
          fi
          if ! local_commit="$(git rev-parse --verify --quiet "''${local_sha}^{commit}")"; then
            fail "cannot resolve $local_ref ($local_sha) to a commit"
          fi
          base=""
          if ! is_zero_sha "$remote_sha"; then
            if base_commit="$(git rev-parse --verify --quiet "''${remote_sha}^{commit}")"; then
              base="$base_commit"
            fi
          else
            query_destination
            if [ "''${#destination_oids[@]}" -gt 0 ]; then
              negations=()
              for oid in "''${destination_oids[@]}"; do
                negations+=("''${oid}^{commit}")
              done
              if new_commits="$(git rev-list --topo-order --reverse "$local_commit" --not "''${negations[@]}" 2>/dev/null)"; then
                if [ -z "$new_commits" ]; then
                  base="$local_commit"
                else
                  first_commit="''${new_commits%%$'\n'*}"
                  parents="$(git rev-list --parents -n 1 "$first_commit")"
                  read -r -a parent_fields <<<"$parents"
                  if [ "''${#parent_fields[@]}" -ge 2 ]; then
                    base="''${parent_fields[1]}"
                  fi
                fi
              fi
            fi
          fi
          if [ "$base" = "$local_commit" ]; then
            continue
          fi
          spec_commits+=("$local_commit")
          spec_bases+=("$base")
          if [ -n "$base" ]; then
            range="$base..$local_commit"
          else
            range="$local_commit"
          fi
          if [ -z "''${seen_range[$range]:-}" ]; then
            seen_range[$range]=1
            ranges+=("$range")
          fi
        done

        if [ "''${#ranges[@]}" -gt 0 ]; then
          echo "Currently running: gitleaks"
          for range in "''${ranges[@]}"; do
            ${pkgs.gitleaks}/bin/gitleaks git --log-opts="$range" --verbose --redact
          done
        fi

        rustfmt_announced=0
        dprint_announced=0
        for i in "''${!spec_commits[@]}"; do
          local_commit="''${spec_commits[$i]}"
          base="''${spec_bases[$i]}"
          changed_file="$work_dir/changes-$i"
          if [ -n "$base" ]; then
            git diff --name-only -z --diff-filter=ACMR "$base...$local_commit" >"$changed_file" 2>/dev/null ||
              git diff --name-only -z --diff-filter=ACMR "$base" "$local_commit" >"$changed_file" ||
              fail "cannot list changed files for $local_commit"
          else
            git ls-tree -r -z --name-only "$local_commit" >"$changed_file" ||
              fail "cannot list files for $local_commit"
          fi
          spec_root="$work_dir/spec-$i"
          mkdir -p -- "$spec_root"
          rust_paths=()
          other_paths=()
          while IFS= read -r -d "" path; do
            case "/$path/" in
            *"/../"* | *"/./"* | *"//"*) fail "unsafe path in pushed commit: $path" ;;
            esac
            case "$path" in
            *.rs)
              case "$path" in
              */fixtures/* | */snapshots/* | benchmarks/apps/* | */tests/ui/*) continue ;;
              esac
              ;;
            esac
            object_type="$(git cat-file -t "$local_commit:$path")"
            [ "$object_type" = "blob" ] || continue
            target="$spec_root/$path"
            mkdir -p -- "$(dirname -- "$target")"
            git cat-file blob "$local_commit:$path" >"$target"
            case "$path" in
            *.rs) rust_paths+=("./$path") ;;
            *) other_paths+=("./$path") ;;
            esac
          done <"$changed_file"
          if [ "''${#rust_paths[@]}" -gt 0 ]; then
            if [ "$rustfmt_announced" -eq 0 ]; then
              echo "Currently running: leptoskit format (changed files)"
              rustfmt_announced=1
            fi
            (
              cd "$spec_root"
              ${currentDir}/.devenv/profile/bin/rustfmt --check --edition 2024 \
                --config-path "$repo_root/rustfmt.toml" --config newline_style=Unix \
                --config skip_children=true -- "''${rust_paths[@]}"
            )
          fi
          if [ "''${#other_paths[@]}" -gt 0 ]; then
            [ -f "$repo_root/dprint.json" ] || fail "missing dprint.json"
            cp -- "$repo_root/dprint.json" "$spec_root/.leptoskit-dprint-config.json"
            if [ -f "$repo_root/setup/.sql-formatter.json" ]; then
              mkdir -p -- "$spec_root/setup"
              cp -- "$repo_root/setup/.sql-formatter.json" "$spec_root/setup/.sql-formatter.json"
            fi
            if [ "$dprint_announced" -eq 0 ]; then
              echo "Currently running: dprint check (changed files)"
              dprint_announced=1
            fi
            (
              cd "$spec_root"
              ${pkgs.dprint}/bin/dprint check --config .leptoskit-dprint-config.json \
                --allow-no-files -- "''${other_paths[@]}"
            )
          fi
        done

        monostyle_script="$repo_root/setup/scripts/monostyle_check.sh"
        if [ ! -f "$monostyle_script" ]; then
          echo "monostyle: skipping readability check; $monostyle_script is missing from this checkout"
        elif ! git rev-parse --verify --quiet "refs/remotes/origin/main^{commit}" >/dev/null; then
          echo "monostyle: skipping readability check; refs/remotes/origin/main is not available locally"
        else
          declare -A seen_monostyle_commit=()
          for local_commit in "''${spec_commits[@]}"; do
            if [ -n "''${seen_monostyle_commit[$local_commit]:-}" ]; then
              continue
            fi
            seen_monostyle_commit[$local_commit]=1
            if ! base="$(git merge-base "$local_commit" refs/remotes/origin/main 2>/dev/null)"; then
              echo "monostyle: skipping $local_commit; no merge-base with refs/remotes/origin/main"
              continue
            fi
            if [ "$base" = "$local_commit" ]; then
              echo "monostyle: skipping $local_commit; it is the merge-base with refs/remotes/origin/main"
              continue
            fi
            echo "Currently running: monostyle"
            PATH="${pkgs.jq}/bin:$PATH" MONOSTYLE_BIN="${monostyle}/bin/monostyle" \
              bash "$monostyle_script" compare "$local_commit" "$base"
          done
        fi
      '';
      description = "Scan pushed commits for secrets, check changed-file formatting, and block readability drops.";
      binary = "bash";
    };
    "lint:push" = {
      exec = ''
        set -euo pipefail

        run_step() {
          local name="$1"
          shift
          echo "Currently running: $name"
          "$@"
        }

        # Sibling scripts are addressed absolutely so the run also works
        # outside `devenv shell`, where the profile bin dir is not on PATH.
        # This is the manual full local CI suite, not the pre-push hook.
        # Scan the branch's complete history, including every commit being
        # pushed. Local tool checkpoint refs are not repository history and
        # can contain audit reports or snapshots from unrelated worktrees.
        run_step "gitleaks detect" ${pkgs.gitleaks}/bin/gitleaks detect --log-opts=HEAD --verbose --redact
        run_step "lint:clippy" ${currentDir}/.devenv/profile/bin/lint:clippy
        run_step "lint:clippy:wasm" ${currentDir}/.devenv/profile/bin/lint:clippy:wasm
        run_step "lint:monostyle" ${currentDir}/.devenv/profile/bin/lint:monostyle
        run_step "lint:images" ${currentDir}/.devenv/profile/bin/lint:images
        run_step "lint:leptoskit" ${currentDir}/.devenv/profile/bin/lint:leptoskit
        run_step "lint:docs" ${currentDir}/.devenv/profile/bin/lint:docs
        run_step "lint:format" ${currentDir}/.devenv/profile/bin/lint:format
        run_step "lint:kotlin" ${currentDir}/.devenv/profile/bin/lint:kotlin
        ${lib.optionalString pkgs.stdenv.hostPlatform.isDarwin ''
          run_step "lint:swift" ${currentDir}/.devenv/profile/bin/lint:swift
        ''}
        run_step "test:cargo" ${currentDir}/.devenv/profile/bin/test:cargo
        run_step "security:zizmor" ${currentDir}/.devenv/profile/bin/security:zizmor
        run_step "lint:releases" ${currentDir}/.devenv/profile/bin/lint:releases
        run_step "schema:check" ${currentDir}/.devenv/profile/bin/schema:check
        run_step "deny:check" ${currentDir}/.devenv/profile/bin/deny:check
      '';
      description = "Run the full local CI lint and test suite by hand (not the pre-push hook).";
      binary = "bash";
    };
    "lint:clippy" = {
      exec = ''
        set -euo pipefail
        # Every warning fails: rustc's, clippy's, and cargo's own, so
        # warning-only regressions never reach CI or a pushed branch.
        bash "$(git rev-parse --show-toplevel)/setup/scripts/clippy.sh"
      '';
      description = "Check that all rust lints are passing with warnings denied.";
      binary = "bash";
    };
    # Code behind `cfg(target_arch = "wasm32")` only lints for wasm. The other
    # targets need their own C compilers for the crates with C sources, so
    # CI lints them on each platform's runner (`setup/scripts/clippy.sh`).
    "lint:clippy:wasm" = {
      exec = ''
        set -euo pipefail
        bash "$(git rev-parse --show-toplevel)/setup/scripts/clippy.sh" wasm32-unknown-unknown
      '';
      description = "Lint the browser and guest code, with warnings denied.";
      binary = "bash";
    };
    # The tree is held to the thresholds in monostyle.toml, and devenv.nix to
    # 100, so a change cannot lower either bar unnoticed.
    "lint:monostyle" = {
      exec = ''
        set -euo pipefail
        root="$(git rev-parse --show-toplevel)"
        PATH="${pkgs.jq}/bin:$PATH" MONOSTYLE_BIN="${monostyle}/bin/monostyle" \
          bash "$root/setup/scripts/monostyle_check.sh" working-tree
      '';
      description = "Hold the tree to monostyle's 80 floor and devenv.nix to 100.";
      binary = "bash";
    };
    # Images are hosted, not committed (docs/agents/images.md); the allowlist
    # holds only fixtures, brand vectors, and toolchain scaffolding.
    "lint:images" = {
      exec = ''
        set -euo pipefail
        bash "$(git rev-parse --show-toplevel)/setup/scripts/check_images.sh"
      '';
      description = "Check tracked images against the hosting rule and allowlist.";
      binary = "bash";
    };
    # The examples show apps how to write leptoskit, so they pass its own
    # project rules, each under its own `[lint]` table.
    "lint:leptoskit" = {
      exec = ''
        set -euo pipefail
        cargo run --quiet --locked --package leptoskit_lint --features cli --bin leptoskit-lint -- \
          --deny-warnings examples
      '';
      description = "Check the examples against the leptoskit project rules.";
      binary = "bash";
    };
    "lint:kotlin" = {
      exec = ''
        set -euo pipefail
        ktlint 'crates/**/*.kt' 'crates/**/*.kts' 'examples/**/*.kt'
      '';
      description = "Lint native Android plugin sources with ktlint.";
      binary = "bash";
    };
    "lint:swift" = {
      exec = ''
        set -euo pipefail
        swiftlint lint --strict --config .swiftlint.yml
      '';
      description = "Lint Apple plugin sources on macOS with SwiftLint.";
      binary = "bash";
    };
    "test:plugins:guest" = {
      exec = ''
        set -euo pipefail
        # Honor the protected target directory used by local and CI checks.
        guest_target="''${CARGO_TARGET_DIR:-$(pwd)/target}"
        case "$guest_target" in
          /*) ;;
          *) guest_target="$(pwd)/$guest_target" ;;
        esac
        cargo build --locked --release --target wasm32-unknown-unknown --package plugin_guest_probe
        LEPTOSKIT_PLUGIN_GUEST="$guest_target/wasm32-unknown-unknown/release/plugin_guest_probe.wasm" \
          cargo test --locked --package leptoskit_wasm --test plugins compiled_rust_guest
        cargo build --locked --release --target wasm32-unknown-unknown --package plugin_replies_probe
        LEPTOSKIT_PLUGIN_REPLY_GUEST="$guest_target/wasm32-unknown-unknown/release/plugin_replies_probe.wasm" \
          cargo test --locked --package leptoskit_wasm --test plugin_replies
        # The native runtime's real cancellable timer: a guest sleeps, abandons
        # a longer sleep, and runs real query retries, expiry, and intervals.
        # The native analytics client: offline, saved in the app's files, and
        # sent with the next run's events.
        cargo build --locked --release --target wasm32-unknown-unknown --package analytics_guest_probe
        analytics_probes="$(mktemp -d)"
        trap 'rm -rf "$analytics_probes"' EXIT
        cp "$guest_target/wasm32-unknown-unknown/release/analytics_guest_probe.wasm" "$analytics_probes/plain.wasm"
        cargo build --locked --release --target wasm32-unknown-unknown --package analytics_guest_probe --features typed
        LEPTOSKIT_ANALYTICS_GUEST="$analytics_probes/plain.wasm" \
          LEPTOSKIT_ANALYTICS_TYPED_GUEST="$guest_target/wasm32-unknown-unknown/release/analytics_guest_probe.wasm" \
          cargo test --locked --package leptoskit_wasm --test analytics_guest
        cargo build --locked --release --target wasm32-unknown-unknown --package timer_guest_probe
        LEPTOSKIT_TIMER_GUEST="$guest_target/wasm32-unknown-unknown/release/timer_guest_probe.wasm" \
          cargo test --locked --package leptoskit_wasm --test timers compiled_rust_guest
        # The notifications native enrollment's real guest control flow:
        # the plugin guest and the RPC client over the HTTP plugin, with
        # the OS and the service played by the host test.
        cargo build --locked --release --target wasm32-unknown-unknown --package notifications_guest_probe
        LEPTOSKIT_NOTIFICATIONS_GUEST="$guest_target/wasm32-unknown-unknown/release/notifications_guest_probe.wasm" \
          cargo test --locked --package leptoskit_wasm --test notifications_guest
        # A debug build keeps every import its dependencies link, so any
        # wasm-bindgen import reactive_graph adds outside the interpreter's
        # shim set fails here rather than on a device.
        cargo build --locked --target wasm32-unknown-unknown --package hooks_guest_probe
        LEPTOSKIT_HOOKS_GUEST="$guest_target/wasm32-unknown-unknown/debug/hooks_guest_probe.wasm" \
          cargo test --locked --package leptoskit_wasm --test hooks_guest
        # A screen's remembered state survives the runtime's rebuilds and
        # leaves with the screen.
        cargo build --locked --target wasm32-unknown-unknown --package rebuild_guest_probe
        LEPTOSKIT_REBUILD_GUEST="$guest_target/wasm32-unknown-unknown/debug/rebuild_guest_probe.wasm" \
          cargo test --locked --package leptoskit_wasm --test rebuild_guest
        # A screen that keeps its state in plain values builds once per
        # event, and not for an event its handler says changed nothing.
        cargo build --locked --target wasm32-unknown-unknown --package plain_guest_probe
        LEPTOSKIT_PLAIN_GUEST="$guest_target/wasm32-unknown-unknown/debug/plain_guest_probe.wasm" \
          cargo test --locked --package leptoskit_wasm --test plain_guest
        # An agent's document, interpreted by an ordinary guest: what a
        # published app runs when an agent sends it interface as text.
        cargo build --locked --target wasm32-unknown-unknown --package agent_ui_guest_probe
        LEPTOSKIT_AGENT_UI_GUEST="$guest_target/wasm32-unknown-unknown/debug/agent_ui_guest_probe.wasm" \
          cargo test --locked --package leptoskit_wasm --test agent_ui_guest
        # The soundboard example presses its way through the audio engine:
        # a load, a play the mixer renders, and the end of the voice.
        cargo build --locked --target wasm32-unknown-unknown --package soundboard_example
        LEPTOSKIT_SOUNDBOARD_GUEST="$guest_target/wasm32-unknown-unknown/debug/soundboard_example.wasm" \
          cargo test --locked --package leptoskit_plugin_audio --test soundboard_guest
        # The same guest with DevTools, in a real app reporting to a fake
        # hub. Its own target directory keeps the build above as it is.
        cargo build --locked --target wasm32-unknown-unknown --package hooks_guest_probe \
          --features devtools --target-dir "$guest_target/devtools-guest"
        LEPTOSKIT_DEVTOOLS_GUEST="$guest_target/devtools-guest/wasm32-unknown-unknown/debug/hooks_guest_probe.wasm" \
          cargo test --locked --package leptoskit_bridge_ffi --features devtools --test devtools_guest
      '';
      description = "Run compiled Rust plugin, hooks, agent UI, and soundboard guests through the interpreter.";
      binary = "bash";
    };
    "test:plugins:guest-isolation" = {
      exec = ''
        set -euo pipefail
        cargo check --locked --target wasm32-unknown-unknown --no-default-features \
          --package leptoskit_bridge --package leptoskit_plugin_http --package leptoskit_plugin_websocket \
          --features leptoskit_bridge/guest,leptoskit_plugin_http/guest,leptoskit_plugin_websocket/guest
        task_guest_tree="$(cargo tree --locked --target wasm32-unknown-unknown \
          --no-default-features --edges normal --prefix none --format '{p}' \
          --package leptoskit_bridge --package leptoskit_plugin_http --package leptoskit_plugin_websocket \
          --features leptoskit_bridge/guest,leptoskit_plugin_http/guest,leptoskit_plugin_websocket/guest)"
        if grep -Eq '^(tokio|tokio-util|wasm-bindgen|js-sys|web-sys) v' <<< "$task_guest_tree"; then
          echo "Interpreter guest acquired an async host or browser dependency" >&2
          exit 1
        fi
        task_bridge_tree="$(cargo tree --locked --package leptoskit_bridge \
          --no-default-features --edges normal --prefix none --format '{p}')"
        if grep -Eq '^(tokio|tokio-util) v' <<< "$task_bridge_tree"; then
          echo "Default bridge acquired an async runtime dependency" >&2
          exit 1
        fi
        cargo test --locked --package leptoskit_bridge --no-default-features --test allocations
      '';
      description = "Check interpreter guests and the default bridge stay free of host runtimes and browser imports.";
      binary = "bash";
    };
    "test:plugins:async" = {
      exec = ''
        set -euo pipefail
        cargo test --locked --package leptoskit_bridge --package leptoskit_bridge_ffi \
          --package leptoskit_plugin_http --package leptoskit_plugin_websocket \
          --features leptoskit_bridge/async-host,leptoskit_bridge_ffi/async-host,leptoskit_plugin_http/async-host,leptoskit_plugin_websocket/async-host
      '';
      description = "Exercise optional async host jobs, scoped HTTP/WebSocket I/O and resource cleanup.";
      binary = "bash";
    };
    "test:plugins:browser" = {
      exec = ''
        set -euo pipefail
        export WASM_BINDGEN_TEST_WEBDRIVER_JSON="$(bash "$DEVENV_ROOT/setup/scripts/chrome_for_tests.sh")"
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --locked --target wasm32-unknown-unknown \
            --package leptoskit_plugin_accessibility \
            --package leptoskit_plugin_audio \
            --package leptoskit_plugin_battery \
            --package leptoskit_plugin_device \
            --package leptoskit_plugin_dialog \
            --package leptoskit_plugin_document_picker \
            --package leptoskit_plugin_cellular \
            --package leptoskit_plugin_image_picker \
            --package leptoskit_plugin_screen_orientation \
            --package leptoskit_plugin_sharing \
            --package leptoskit_plugin_filesystem \
            --package leptoskit_plugin_network \
            --package leptoskit_plugin_network_info \
            --package leptoskit_plugin_posture \
            --package leptoskit_plugin_keep_awake \
            --package leptoskit_plugin_speech \
            --package leptoskit_plugin_store \
            --features leptoskit_plugin_store/async-storage \
            --package leptoskit_plugin_http \
            --package leptoskit_plugin_logging \
            --package leptoskit_plugin_notifications \
            --package leptoskit_plugin_location \
            --package leptoskit_plugin_image_manipulator \
            --package leptoskit_sensor
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo test --locked --target wasm32-unknown-unknown \
            --package leptoskit_plugin_crypto --features web
        CHROMEDRIVER="$DEVENV_PROFILE/bin/chromedriver" \
          cargo run --locked --package leptoskit_plugin_websocket \
            --example browser_test_server -- --test
      '';
      description = "Exercise browser plugin APIs and cancellation in real Chrome.";
      binary = "bash";
    };
    "test:plugins:apple" = {
      exec = ''
        set -euo pipefail
        cargo test --locked --package leptoskit_bridge_ffi --features app,async-host \
          --test apple_async_lifecycle
        cargo build --locked --package leptoskit_bridge_ffi --features async-host
        rust_lib="$(pwd)/target/debug"
        swift test --package-path crates/leptoskit_bridge_ffi -Xlinker -L -Xlinker "$rust_lib"
        for manifest in crates/leptoskit_plugin_*/Package.swift crates/leptoskit_sensor/Package.swift; do
          plugin="$(dirname "$manifest")"
          if [ -d "$plugin/apple-tests" ] || [ -d "$plugin/tests/apple" ]; then
            swift test --package-path "$plugin" -Xlinker -L -Xlinker "$rust_lib"
          else
            swift build --package-path "$plugin" -Xlinker -L -Xlinker "$rust_lib"
          fi
          swift build --package-path "$plugin" \
            --triple arm64-apple-ios17.0-simulator \
            --sdk "$(xcrun --sdk iphonesimulator --show-sdk-path)"
        done
      '';
      description = "Exercise the Rust C ABI through Swift and compile Apple plugins.";
      binary = "bash";
    };
    "test:plugins:jni" = {
      exec = ''
        set -euo pipefail
        LEPTOSKIT_REQUIRE_JNI_TESTS=1 \
          cargo test --locked --package leptoskit_bridge_ffi --features app,async-host \
            --test jni_async_lifecycle
        cargo build --locked --package leptoskit_bridge_ffi
        mkdir -p target/plugin-jni
        task_jdk="''${JAVA_HOME:-$(dirname "$(dirname "$(realpath "$(command -v javac)")")")}"
        case "$(uname -s)" in
          Darwin)
            platform=darwin
            extension=dylib
            link_flags=(-dynamiclib)
            cxx=(/usr/bin/xcrun --sdk macosx clang++)
            ;;
          Linux)
            platform=linux
            extension=so
            link_flags=(-shared -ldl -lpthread -lm)
            cxx=("''${CXX:-c++}")
            ;;
          *) echo "JNI smoke tests require macOS or Linux" >&2; exit 1 ;;
        esac
        "''${cxx[@]}" -std=c++20 -Wall -Wextra -Werror -fPIC \
          -I "$task_jdk/include" -I "$task_jdk/include/$platform" \
          crates/leptoskit_bridge_ffi/android/bridge.cpp \
          target/debug/libleptoskit_bridge_ffi.a \
          "''${link_flags[@]}" -o "target/plugin-jni/libleptoskit_bridge_jni.$extension"
        kotlinc crates/leptoskit_bridge_ffi/android/NativePlugin.kt \
          crates/leptoskit_bridge_ffi/android-tests/BridgeSmoke.kt \
          -include-runtime -d target/plugin-jni/smoke.jar
        java -Djava.library.path=target/plugin-jni -jar target/plugin-jni/smoke.jar
      '';
      description = "Exercise real Kotlin/JNI calls, grants, and direct Rust buffer ownership.";
      binary = "bash";
    };
    "bench:bridge" = {
      exec = ''
        set -euo pipefail
        cargo run --release --package leptoskit_bridge --example roundtrip
      '';
      description = "Measure binary transport roundtrips, excluding native operations and scheduling.";
      binary = "bash";
    };
    "docs:update" = {
      exec = ''
        set -euo pipefail
        cd "$(git rev-parse --show-toplevel)"
        mdt update
      '';
      description = "Sync README and Rust documentation from MDT templates.";
      binary = "bash";
    };
    "lint:docs" = {
      exec = ''
        set -euo pipefail
        cd "$(git rev-parse --show-toplevel)"
        mdt check
      '';
      description = "Reject drift between MDT templates and documentation.";
      binary = "bash";
    };
    "lint:format" = {
      exec = ''
        set -euo pipefail
        cd "$(git rev-parse --show-toplevel)"
        ${currentDir}/.devenv/profile/bin/leptoskit:format --check
        ${pkgs.dprint}/bin/dprint check
      '';
      description = "Check that all files are formatted.";
      binary = "bash";
    };
    "security:zizmor" = {
      exec = ''
        set -euo pipefail
        # --no-online-audits keeps the gate reproducible and sandbox-friendly;
        # offline audits still cover workflow injection, credential persistence,
        # dependency pinning, and permissions hardening.
        zizmor --no-online-audits --no-progress .github
      '';
      description = "Audit GitHub Actions workflows and composite actions with zizmor.";
      binary = "bash";
    };
    "lint:releases" = {
      exec = ''
        set -euo pipefail
        monochange step validate
        monochange check
      '';
      description = "Validate the release configuration and changesets.";
      binary = "bash";
    };
    "lint:ci" = {
      exec = ''
        set -euo pipefail
        monochange ci check \
          --workflow .github/workflows/ci.yml \
          --workflow .github/workflows/main-verification.yml \
          --workflow .github/workflows/native-ui.yml \
          --workflow .github/workflows/harmonyos.yml \
          --workflow .github/workflows/notifications-native.yml
      '';
      description = "Check the [ci] gate configuration against the five gated GitHub workflows.";
      binary = "bash";
    };
    "release:preview" = {
      exec = ''
        set -euo pipefail
        monochange run release --format markdown
      '';
      description = "Preview the next release without committing anything.";
      binary = "bash";
    };
    "release:publish-check" = {
      exec = ''
        set -euo pipefail
        monochange run publish-check
      '';
      description = "Dry-run the publish path and report what would ship.";
      binary = "bash";
    };
    "deny:check" = {
      exec = ''
        set -euo pipefail
        cargo deny --workspace --all-features check
      '';
      description = "Run cargo-deny advisories, licenses, bans, and sources checks.";
      binary = "bash";
    };

    "ios_sim_run" = {
      exec = ''
        set -euo pipefail
        exec bash "$DEVENV_ROOT/setup/scripts/ios_probe_run.sh"
      '';
      description = "Run the platform probe on the iOS simulator.";
      binary = "bash";
    };
    "android_emulator_run" = {
      exec = ''
        set -euo pipefail
        exec bash "$DEVENV_ROOT/setup/scripts/android_probe_run.sh"
      '';
      description = "Run the platform probe on an Android device or emulator.";
      binary = "bash";
    };
    "bench:cli" = {
      exec = ''
        set -euo pipefail
        hyperfine --warmup 2 \
          'cargo run --quiet --release --package leptoskit_cli --bin leptoskit -- --version'
      '';
      description = "Benchmark the CLI startup overhead with hyperfine.";
      binary = "bash";
    };
    "bench:build" = {
      exec = ''
        set -euo pipefail
        repo_root="$(git rev-parse --show-toplevel)"
        fixture="$(bash "$repo_root/setup/scripts/bench_fixture.sh")"
        cli="$repo_root/target/release/leptoskit"
        if [ ! -x "$cli" ]; then
          echo "building the release CLI first..."
          cargo build --release --package leptoskit_cli --bin leptoskit
        fi

        # First run populates cargo's cache so the benchmark measures the
        # leptoskit pipeline, not a cold rustc.
        (cd "$fixture" && "$cli" build --out dist >/dev/null 2>&1 || true)

        hyperfine --shell default --warmup 1 \
          -n "no-change rebuild" \
          "cd '$fixture' && '$cli' build --out dist"

        # The incremental run restores a pristine copy of the client source
        # before every iteration, then appends one unique line, so each
        # iteration measures exactly one source change and a failed build
        # cannot leave the edit behind.
        client_src="$fixture/crates/fixture_client/src/lib.rs"
        pristine="$(mktemp)"
        cp "$client_src" "$pristine"
        trap 'cp "$pristine" "$client_src"; rm -f "$pristine"' EXIT

        hyperfine --shell bash --warmup 0 --runs 5 \
          --prepare "cp '$pristine' '$client_src' && printf '// touch %s-%s\\n' \"\$\$\" \"\$RANDOM\" >> '$client_src'" \
          -n "one-line source change" \
          "cd '$fixture' && '$cli' build --out dist"
      '';
      description = "Benchmark cached and incremental web builds with hyperfine.";
      binary = "bash";
    };

    "schema:update" = {
      exec = ''
        set -euo pipefail
        cargo run --quiet --locked --package leptoskit_config --features schema --example schema
        cargo run --quiet --locked --package leptoskit_testing --features schema --example testing_schema
      '';
      description = "Generate public configuration and control schemas from Rust types.";
      binary = "bash";
    };
    "schema:check" = {
      exec = ''
        set -euo pipefail
        cargo run --quiet --locked --package leptoskit_config --features schema --example schema -- --check
        cargo run --quiet --locked --package leptoskit_testing --features schema --example testing_schema -- --check
      '';
      description = "Check public configuration and control schemas for drift.";
      binary = "bash";
    };
    "docs:check" = {
      exec = ''
        set -euo pipefail
        dprint check readme.md docs/
      '';
      description = "Check that documentation files are formatted.";
      binary = "bash";
    };
    "docs:build" = {
      exec = ''
        set -euo pipefail
        ${keepProcMacrosLoadable}
        repo_root="$(git rev-parse --show-toplevel)"
        schema:check
        cargo run --quiet --release --package leptoskit_docs_site -- build --out "$repo_root/docs/dist"
      '';
      description = "Build the documentation site into docs/dist.";
      binary = "bash";
    };
    "docs:serve" = {
      exec = ''
        set -euo pipefail
        ${keepProcMacrosLoadable}
        repo_root="$(git rev-parse --show-toplevel)"
        cargo run --quiet --release --package leptoskit_docs_site -- serve --out "$repo_root/docs/dist" "$@"
      '';
      description = "Serve the documentation site with live reload.";
      binary = "bash";
    };
    "site:serve" = {
      exec = ''
        set -euo pipefail
        ${keepProcMacrosLoadable}
        repo_root="$(git rev-parse --show-toplevel)"
        cargo build --locked -p leptoskit_cli --bin leptoskit
        cargo build --locked -p leptoskit_app --features site --bin leptoskit-site
        "$repo_root/target/debug/leptoskit-site" --public-only --url http://127.0.0.1:4400 \
          --cli "$repo_root/target/debug/leptoskit" --out "$repo_root/docs/dist"
        node -e '
          const http = require("node:http");
          const fs = require("node:fs");
          const path = require("node:path");
          const root = path.resolve(process.argv[1]);
          const mime = {
            ".html": "text/html; charset=utf-8",
            ".css": "text/css; charset=utf-8",
            ".js": "text/javascript; charset=utf-8",
            ".mjs": "text/javascript; charset=utf-8",
            ".json": "application/json; charset=utf-8",
            ".wasm": "application/wasm",
            ".svg": "image/svg+xml",
            ".png": "image/png",
            ".jpg": "image/jpeg",
            ".webp": "image/webp",
            ".woff2": "font/woff2",
            ".txt": "text/plain; charset=utf-8",
            ".md": "text/markdown; charset=utf-8",
            ".riv": "application/octet-stream",
          };
          http.createServer((req, res) => {
            const urlPath = decodeURIComponent((req.url || "/").split("?")[0]);
            let target = path.resolve(root, "." + urlPath);
            if (!target.startsWith(root)) { res.writeHead(403); res.end(); return; }
            if (fs.existsSync(target) && fs.statSync(target).isDirectory()) {
              if (!urlPath.endsWith("/")) { res.writeHead(308, { Location: urlPath + "/" }); res.end(); return; }
              target = path.join(target, "index.html");
            }
            if (!fs.existsSync(target) || !fs.statSync(target).isFile()) { res.writeHead(404); res.end("Not found"); return; }
            res.writeHead(200, { "Content-Type": mime[path.extname(target)] || "application/octet-stream" });
            fs.createReadStream(target).pipe(res);
          }).listen(4400, "127.0.0.1", () => console.log("Serving " + root + " on http://127.0.0.1:4400"));
        ' "$repo_root/docs/dist"
      '';
      description = "Package and serve the full public website including playable Wasm examples.";
      binary = "bash";
    };

    "setup:vscode" = {
      exec = ''
        set -euo pipefail
        rm -rf .vscode
        cp -r $DEVENV_ROOT/setup/editors/vscode .vscode
      '';
      description = "Setup the environment for vscode.";
      binary = "bash";
    };
    "setup:helix" = {
      exec = ''
        set -euo pipefail
        rm -rf .helix
        cp -r $DEVENV_ROOT/setup/editors/helix .helix
      '';
      description = "Setup for the helix editor.";
      binary = "bash";
    };
    "setup:ci" = {
      exec = ''
        set -euo pipefail
        # update github ci path
        echo "$DEVENV_PROFILE/bin" >> $GITHUB_PATH

        # update github ci environment
        echo "DEVENV_PROFILE=$DEVENV_PROFILE" >> $GITHUB_ENV

        # Later steps run outside devenv. Keep Rust's host linker and C/C++
        # compilers with the Nix libraries, and retain the pinned browser path.
        ${lib.concatStringsSep "\n" (
          lib.mapAttrsToList (
            name: value: ''echo ${lib.escapeShellArg "${name}=${value}"} >> "$GITHUB_ENV"''
          ) linuxBuildEnvironment
        )}

        # prepend common compilation lookup paths; the `:-` defaults matter
        # because Linux runners do not export several of these, and `set -u`
        # treats the unbound expansion as a failure.
        echo "PKG_CONFIG_PATH=''${PKG_CONFIG_PATH:-}" >> $GITHUB_ENV
        # Keep nix libstdc++ for commands inside this shell. Drop it from the
        # environment later steps inherit: they link with the runner's cc, and
        # inheriting the nix library loads nix libm against the runner's libc.
        ci_ld_library_path="''${LD_LIBRARY_PATH:-}"
        if [ -n "''${LEPTOSKIT_NIX_LIBCXX:-}" ]; then
          case "$ci_ld_library_path" in
            "$LEPTOSKIT_NIX_LIBCXX")
              ci_ld_library_path=""
              ;;
            "$LEPTOSKIT_NIX_LIBCXX:"*)
              ci_ld_library_path="''${ci_ld_library_path#"$LEPTOSKIT_NIX_LIBCXX:"}"
              ;;
          esac
        fi
        echo "LD_LIBRARY_PATH=$ci_ld_library_path" >> $GITHUB_ENV
        echo "LIBRARY_PATH=''${LIBRARY_PATH:-}" >> $GITHUB_ENV
        echo "C_INCLUDE_PATH=''${C_INCLUDE_PATH:-}" >> $GITHUB_ENV

        # these provide shell completions / default config options
        echo "XDG_DATA_DIRS=''${XDG_DATA_DIRS:-}" >> $GITHUB_ENV
        echo "XDG_CONFIG_DIRS=''${XDG_CONFIG_DIRS:-}" >> $GITHUB_ENV

        echo "DEVENV_DOTFILE=$DEVENV_DOTFILE" >> $GITHUB_ENV
        echo "DEVENV_ROOT=$DEVENV_ROOT" >> $GITHUB_ENV
        echo "DEVENV_STATE=$DEVENV_STATE" >> $GITHUB_ENV
      '';
      description = "Setup devenv for GitHub Actions";
      binary = "bash";
    };
  };
}
