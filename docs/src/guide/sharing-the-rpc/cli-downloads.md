# Host CLI downloads with your app

Give users a download link that follows your web deployment. For example, an app at `https://todos.example` can serve its Linux command line at `/assets/cli/index.html` and its signed release manifest at `/assets/cli/manifest.json`.

## Pin your signing key

Start with a [local CLI release](clients.md#ship-your-own-command-line). Keep the dedicated Ed25519 seed in your secret store and supply it to `lk cli publish` as `LEPTOSKIT_CLI_SIGNING_KEY`. Copy the **public key** printed by that command into `leptoskit.toml`. Replace the placeholder below with all 64 lowercase hex characters. Keep the seed out of the project and the Cloud environment.

```toml
[cli]
enabled = true
operations = ["list_todos"]
server_url = "https://todos.example"

[cli.publish]
provider = "cloud"
public_key = "YOUR_PUBLIC_KEY"
targets = ["x86_64-unknown-linux-gnu"]
```

Cloud requires `public_key`. It’s optional for local, GitHub and S3 releases. When you set it, `lk cli publish` checks that `LEPTOSKIT_CLI_SIGNING_KEY` matches before fetching the RPC spec or building the CLI. A dry run uses a temporary key and skips this check.

This example builds for x86-64 Linux. To offer macOS or Windows as well, add their Rust target triples and provide the corresponding [native builds](clients.md#ship-your-own-command-line). List the same targets wherever you publish and deploy. Without an explicit list both commands use `cli.target`, falling back to the host.

## Stage and deploy

For a linked Cloud project (`[cloud].project`), run the following commands in the app directory for each new `app.version`. If the staged local release already matches the app, binary name, version, targets and key, skip the publish step.

```bash
lk cli publish
lk deploy
```

Publishing checks your key and stages the signed release in `.leptoskit/cli/releases/<name>-v<version>/`. A dry run leaves no release. Deploying needs the staged files and the public key. You can remove the signing seed from the environment before deploying. For your first [Cloud deployment](../24-deploying.md), run `lk cloud login` and `lk cloud launch` after staging to link and deploy the app.

Deployment verifies the signature, file names, sizes and SHA-256 checksums before uploading the project. It includes the signed manifest, the verified archives and checksum files, and a download page generated from the manifest. The local release directory stays on your machine. A missing or mismatched release stops the upload. Restore the original signed files or publish a new version.

The web build copies the downloads from the configured `build.inputs.assets` directory into `assets/cli/` in the site output. The generated server serves that directory under `/assets/cli/` even when you use a custom input directory or a nested app. A custom server must serve the site's `assets` directory at `/assets`. Keep the generated file paths free of conflicting files and ignore rules.

## Verify a download

Give users your public key through a separate trusted channel. The manifest contains a copy of the key, which alone cannot establish who signed it. An installer using `leptoskit_cli::app_cli::release` can deserialize `manifest.json` as `SignedRelease`, call `verify(app_name, pinned_key)`, check the binary name and version, then call `verify` on the selected artifact with the downloaded archive bytes.

After verification, extract the tar.gz file and put the executable on your PATH. Run `todos --help` on Linux or macOS, or `todos.exe --help` on Windows.

## Check for a newer release

Once you have a trusted copy built with `[cli.publish].public_key`, you can check for updates on Linux, macOS or Windows. For example, run these commands with the `todos` client above.

```bash
todos update --check
todos update --download todos-new.tar.gz
```

The first command checks the signed manifest for your app, binary and platform. Add `--json` to read `result.available` in a script. The second command saves a newer archive only after verifying its size and SHA-256. Choose a new file path. The client never checks automatically, installs software or runs the download.

Cloud builds use `/assets/cli/manifest.json` on the origin embedded at build time. To use another host, add `--manifest-url https://downloads.example/todos/manifest.json` to either command. Serve the manifest and archives together over public HTTPS without redirects. The client sends no credentials. Use `todos update --help` or `todos update --snapshot` offline.
