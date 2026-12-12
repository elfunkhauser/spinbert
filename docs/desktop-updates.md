# Desktop updates

Spinbert release builds check for updates on startup on macOS and Windows. Debug builds skip the startup check, including when launched with `--simulate`. **Update** installs a signed release once training is idle. On macOS, Spinbert installs the update and runs native shutdown before restarting. On Windows, native shutdown must succeed before Tauri launches the passive NSIS installer and exits Spinbert. **Later** dismisses the update for this launch.

If the startup check fails, Spinbert shows **Couldn’t check for updates** once training is idle. Dismiss the notice to continue. Spinbert checks again on its next launch.

Installed apps need anonymous access to `latest.json` and the installer or archive it references. The configured endpoint is `https://github.com/elfunkhauser/spinbert/releases/latest/download/latest.json`. The repository is public, so GitHub serves both without sign-in. To serve updates elsewhere, configure a different public endpoint in the app.

## Prepare the signing Mac

Back up `~/.tauri/spinbert-updater.key` offline. Installed copies trust its public key. Keep the private key on the signing Mac and out of Git and GitHub Actions.

Install the desktop dependencies and Corepack. Install both macOS Rust targets for the universal app. Install the x86_64 Windows Rust target, `cargo-xwin`, NSIS, and LLVM for the cross-build. Keep Cargo's binary directory and `makensis` and LLVM on `PATH`. The first `cargo-xwin` run downloads the Windows SDK and MSVC runtime.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin x86_64-pc-windows-msvc
cargo install --locked cargo-xwin
sudo port install nsis llvm-21 clang-21
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:/opt/local/libexec/llvm-21/bin:$PATH"
```

## Build the downloadable apps

Install the desktop dependencies (`cd apps/desktop && corepack pnpm install --frozen-lockfile`)
and the native Tauri prerequisites on a Mac with the Windows cross-build tools
listed above. Authenticate the GitHub CLI with access to the repository.

1. Set the version in `apps/desktop/src-tauri/tauri.conf.json` and [regenerate the installer notices](licensing.md#installer-notices), then commit and push the source to `origin/main`.
2. From a clean working tree, run `pnpm release` (or `corepack pnpm release`) at the repository root. It builds a universal macOS DMG for Intel and Apple silicon and a Windows x64 NSIS installer using `cargo-xwin`.
3. The script publishes both installers as `Spinbert-macOS.dmg` and `Spinbert-Windows-setup.exe` on the latest GitHub Release. It uses `v<version>` for the tag and title and records the version, UTC build date and source commit in the release notes. An existing tag or release for that version stops publishing.

`pnpm release --dry-run` previews the build commands, artifact names and notes.
It checks the local working tree and build setup and skips remote checks.

If the Android dependency graph changed, [refresh the Android inventory](licensing.md#refresh-android-notices) before regenerating the installer notices for either desktop release workflow.

These unsigned development builds can trigger Windows SmartScreen or macOS
Gatekeeper. Once a signed updater feed has been published, use the updater release
workflow below. Both the installer links and in-app updater use the latest release,
so subsequent releases must carry the fixed-name installers and `latest.json` together.

## Publish an updater release

1. Bump `version` in `apps/desktop/src-tauri/tauri.conf.json` and [regenerate the installer notices](licensing.md#installer-notices), then commit and push the release source. The version tag must be absent or point to that commit.
2. If the local signing key has a password, supply it via `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` in the local build environment. A normal Tauri build requires no updater signing key.
3. From a clean working tree, run `node scripts/release-desktop.mjs` at the repository root. The script builds a universal macOS archive for Intel and Apple silicon and cross-builds the Windows x86_64 NSIS installer with `cargo-xwin`. It signs both artifacts and publishes them and their `.sig` files with one `latest.json` in the GitHub release for the built commit. The release also carries the fixed-name DMG and Windows setup EXE used by the download links. The manifest lists `darwin-aarch64` and `darwin-x86_64` with the same universal archive URL and signature, alongside `windows-x86_64`.

The Windows installer lacks an Authenticode signature, so Windows SmartScreen can warn when you run it. Spinbert verifies the separate Tauri updater signature before launching the installer for an in-app update.

## Test on localhost

Run these commands in a disposable checkout with the desktop dependencies installed. The script refuses a plain HTTP update feed unless you pass `--allow-insecure-test-build`. Never distribute artifacts from such a build.

```sh
test_dir="$(mktemp -d)"
node scripts/release-desktop.mjs --out "$test_dir" --base-url http://127.0.0.1:8787 --allow-insecure-test-build
tar -xzf "$test_dir/Spinbert.app.tar.gz" -C "$test_dir"
```

To test Windows, keep the first `Spinbert_*_x64-setup.exe` and install it on the Windows test machine. Run the same release command again with `--config '{"version":"0.1.1"}'`, using a version higher than the first build. The script accepts inline JSON or a JSON file with `--config` in local mode.

```sh
python3 -m http.server 8787 --bind 127.0.0.1 --directory "$test_dir" &
open "$test_dir/Spinbert.app"
```

On Windows, copy the newer `latest.json` and NSIS installer to the test machine, serve their directory with `py -m http.server 8787 --bind 127.0.0.1`, and launch the older installed app.

Select **Update** after training is idle. After relaunch, check the installed version in Windows **Installed apps** or, on macOS, with `/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$test_dir/Spinbert.app/Contents/Info.plist"`.
