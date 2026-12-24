# Releasing Posta

How a release is built, what the release workflow does, and what is still needed before a non-technical user can install Posta without security warnings. Nothing here has been run against a real GitHub repository yet: the workflows were checked with `actionlint` but have not been executed.

## What the release workflow produces

`.github/workflows/release.yml` runs when a tag like `v0.1.0` is pushed (or by hand, with an existing tag). It:

1. Creates a **draft** GitHub release for the tag, with generated notes.
2. Builds the desktop app with [tauri-action](https://github.com/tauri-apps/tauri-action) and uploads the installers to the draft:

   | Target | Runner | Files (Tauri's default bundle targets, `"targets": "all"`) |
   |---|---|---|
   | macOS arm64 (`aarch64-apple-darwin`) | `macos-latest` | `.dmg`, `.app.tar.gz` |
   | macOS x64 (`x86_64-apple-darwin`) | `macos-latest`, cross-compiled | `.dmg`, `.app.tar.gz` |
   | Windows x64 (`x86_64-pc-windows-msvc`) | `windows-latest` | `.msi`, `-setup.exe` (NSIS) |
   | Linux x64 (`x86_64-unknown-linux-gnu`) | `ubuntu-22.04` | `.deb`, `.rpm`, `.AppImage` |

3. Builds the standalone `posta` and `posta-mcp` programs for the same four targets and uploads one archive per target (`posta-cli-<tag>-<target>.tar.gz`, `.zip` on Windows) with a `.sha256` file. Each archive also holds `LICENSE`, `NOTICE` and `README.md`.

The release stays a draft until someone publishes it.

## Release checklist

1. Make sure `main` is green in CI (`ci.yml`).
2. Set the new version in all three places (they must match):
   - `Cargo.toml`, `[workspace.package] version`
   - `apps/desktop/package.json`, `version`
   - `apps/desktop/src-tauri/tauri.conf.json`, `version`
3. Run `cargo build` once so `Cargo.lock` picks up the new version, and commit.
4. Tag and push: `git tag v0.2.0 && git push origin v0.2.0`.
5. Wait for the `Release` workflow. Check in each job's log whether signing ran or was skipped (each signing step prints one line saying which).
6. Download every installer from the draft and install it on a clean machine of that OS: macOS arm64, macOS x64 (Intel), Windows 10 or 11, and at least one Debian-based and one Fedora-based Linux. Open the app, connect a test channel, schedule and publish a post.
7. Edit the release notes: what changed, known issues, and which platforms work.
8. Publish the release. Only then does `releases/latest/download/...` point to it (this matters for the updater, below).

## Installing without security warnings

Without the steps below, every OS warns or blocks. What a user sees today with the unsigned builds:

| OS | Unsigned build |
|---|---|
| macOS | Gatekeeper refuses to open the downloaded app ("cannot be opened because Apple cannot check it for malicious software" or "is damaged"). The user has to override it in System Settings > Privacy & Security, which is not reasonable to ask of a non-technical user. |
| Windows | Microsoft Defender SmartScreen shows "Windows protected your PC"; the user has to click "More info" then "Run anyway". |
| Linux | No OS-level signing check for `.deb`, `.rpm` or `.AppImage` files installed by hand. |

### macOS: Developer ID signing and notarisation

Needed:

- A **paid Apple Developer Program membership** (individual or organisation). Organisations need a D-U-N-S number to enrol.
- A **Developer ID Application** certificate, created by the account holder in the Apple Developer account, exported with its private key as a `.p12` file.
- Credentials for notarisation, either:
  - an Apple ID with an app-specific password, plus the Team ID, or
  - an App Store Connect API key (issuer id, key id and the `.p8` file).

Repository secrets read by `release.yml`:

| Secret | Value |
|---|---|
| `APPLE_CERTIFICATE` | The `.p12` file, base64-encoded (`base64 -i cert.p12`) |
| `APPLE_CERTIFICATE_PASSWORD` | The password the `.p12` was exported with |
| `APPLE_SIGNING_IDENTITY` | The certificate's name, for example `Developer ID Application: Name (TEAMID)` |
| `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` | Apple ID notarisation (password = app-specific password) |
| `APPLE_API_ISSUER`, `APPLE_API_KEY`, `APPLE_API_KEY_P8` | API-key notarisation instead (`APPLE_API_KEY_P8` = contents of the `.p8` file) |

When `APPLE_CERTIFICATE` and `APPLE_SIGNING_IDENTITY` are present, the Tauri CLI signs the app; when notarisation credentials are also present it notarises and staples it. When they are absent the step prints "skipped" and the build continues unsigned.

#### Signing your own builds

`make package` signs with a Developer ID certificate from your login keychain when you name it once on that computer:

```sh
git config --local posta.signingIdentity "Developer ID Application: Name (TEAMID)"
```

Without it macOS sees every build as a new program, so the keychain asks for permission again after each install. These builds are signed but not notarised: fine on your own Mac, not for giving to others. The name stays in this copy's `.git/config`.

Not covered yet: the standalone `posta` and `posta-mcp` binaries in the CLI archives are not signed or notarised. Downloaded with a browser, macOS will block them too. They need `codesign --options runtime` with the same Developer ID certificate and a `notarytool submit` of the zip, added to the `binaries` job. If they are shipped inside the app bundle instead (see "Bundling the CLI and MCP server" below), Tauri signs them with the app.

### Windows: code signing

Needed: a code-signing certificate from a certificate authority, or a cloud signing service. Options, all paid:

- An OV (organisation validated) or EV (extended validation) code-signing certificate from a certificate authority. Since 2023 these private keys must live on a hardware token or cloud HSM, so a plain `.pfx` file is often not what you get; you may need the CA's cloud signing tool instead, wired in through Tauri's `bundle.windows.signCommand`.
- Microsoft's cloud signing service (Azure Trusted Signing / Artifact Signing). It needs an Azure subscription and identity validation, and has eligibility rules for individuals and organisations; check the current terms. It is used from Tauri through `signCommand`.

`release.yml` handles the simple case, a certificate available as a `.pfx` file:

| Secret | Value |
|---|---|
| `WINDOWS_CERTIFICATE` | The `.pfx` file, base64-encoded |
| `WINDOWS_CERTIFICATE_PASSWORD` | Its password |

The workflow imports it, then passes its thumbprint, `sha256` and a timestamp server to the Tauri CLI with `--config`. Without the secret the step prints "skipped".

Signing removes the "unknown publisher" label, but SmartScreen also uses download reputation for the publisher and file. A newly signed app may still show the warning until it has built up reputation; do not promise users a warning-free first release on Windows.

Also not covered: signing the standalone `posta.exe` and `posta-mcp.exe` in the CLI zip.

### Linux

- `.deb` and `.rpm` installed by double-clicking or with `apt`/`dnf` from a file show no signature warning. Users of a package repository (an apt or dnf repository we host) would need the repository's GPG key; there is none yet.
- `.AppImage` needs no installation: the user marks it executable and runs it. Tauri can sign AppImages with GPG (`SIGN`, `SIGN_KEY`, `APPIMAGETOOL_SIGN_PASSPHRASE` environment variables), but desktops do not check that signature, so it adds little for non-technical users.
- Flathub (Flatpak) and the Snap Store are the friendliest routes for non-technical Linux users. Both need a separate manifest and a review; none exists yet. Neither costs money to publish.
- The Linux build runs on Ubuntu 22.04 so the binaries work on distributions with glibc 2.35 or newer. Older distributions are not supported.

### Accounts needed

| For | Account | Cost |
|---|---|---|
| macOS signing and notarisation | Apple Developer Program | Paid annual membership |
| Windows signing | A certificate authority, or an Azure subscription for Microsoft's signing service | Paid (certificate or subscription) |
| Linux `.deb`, `.rpm`, `.AppImage` | None | None |
| Flathub or Snap Store (optional) | Flathub (GitHub sign-in) or Ubuntu One | No fee to publish |
| Updater | None beyond GitHub Releases | None |

Prices change and were not checked for this document; look them up on the vendors' own pages before budgeting.

## Auto-update (Tauri updater): not set up yet

The app has no updater today. To add one:

1. Generate an update signing key pair (this is separate from OS code signing):

   ```sh
   cd apps/desktop
   pnpm tauri signer generate -w ~/.tauri/posta-updater.key
   ```

   Keep the private key and its password safe; losing it means existing installs can never update again.
2. Add the updater plugin: the `tauri-plugin-updater` crate in `apps/desktop/src-tauri/Cargo.toml`, `tauri_plugin_updater::Builder::new().build()` in the app builder, `@tauri-apps/plugin-updater` in `package.json`, and the `updater:default` permission in `src-tauri/capabilities/default.json`. Add a "check for updates" flow in the interface.
3. In `tauri.conf.json`, set `bundle.createUpdaterArtifacts` to `true` and add:

   ```json
   "plugins": {
     "updater": {
       "pubkey": "<contents of ~/.tauri/posta-updater.key.pub>",
       "endpoints": [
         "https://github.com/<owner>/<repo>/releases/latest/download/latest.json"
       ]
     }
   }
   ```

4. Add the repository secrets `TAURI_SIGNING_PRIVATE_KEY` (the private key file's contents) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. `release.yml` already exports them when present, and tauri-action then uploads the `.sig` files and a `latest.json` to the release.

Notes:

- `latest.json` is served from the latest *published* release, so drafts are invisible to the updater until published.
- If `createUpdaterArtifacts` is `true` but the signing key secret is missing, the build fails. Add the secret before turning it on.
- On Linux the updater replaces AppImages; users who installed a `.deb` or `.rpm` update through their package manager or by downloading the new package. Check the updater plugin's documentation for the current list of supported formats.
- On macOS, updates only install cleanly when the app is signed with the same Developer ID each time.

## Bundling the CLI and MCP server with the app

`release.yml` and `make package` put `posta` and `posta-mcp` inside the desktop app with Tauri's `bundle.externalBin`, so `posta-mcp --print-config` can point assistants at a stable path that is signed together with the app:

1. `node scripts/prepare-sidecars.mjs [target-triple]` builds both programs in release mode and copies them to `target/sidecars/posta-<triple>` and `target/sidecars/posta-mcp-<triple>` (`.exe` on Windows), the names Tauri expects. On Windows it also builds the Visual C++ runtime into them and stops if a program still needs `VCRUNTIME140.dll`, which a clean Windows does not have. The standalone programs are built the same way.
2. `pnpm tauri build --config ../../scripts/tauri.sidecars.conf.json` merges `externalBin` into the configuration for that build only.

`externalBin` is deliberately kept out of `apps/desktop/src-tauri/tauri.conf.json`: Tauri's build script fails when an external binary is missing, so putting it there would break `cargo test`, `cargo clippy` and `pnpm tauri dev` for anyone who has not built the sidecars first.

Where they end up: next to the app executable (`Posta.app/Contents/MacOS/` on macOS, the install folder on Windows, `/usr/bin` for `.deb` and `.rpm`). Settings → Assistants adds `posta-mcp` to Claude Code and Codex by that path, and shows the setup text for other assistants.

Installing doesn't put `posta` on the user's `PATH`, except with `.deb` and `.rpm` (`/usr/bin`). **Add the posta command** in Settings → Assistants does (`crates/posta-core/src/terminal_command.rs`, guide: [guides/command-line.md](guides/command-line.md)): a link in `/usr/local/bin` on macOS, the install folder on the user's own `PATH` on Windows. Both point at the installed program, so an update needs nothing. Uninstalling removes neither: the NSIS and MSI uninstallers don't clean the user's `PATH`, so the guide says to click Remove first. An AppImage can't add it. `posta-mcp` stays off the `PATH`: assistants start it by its full path.
