<img src="Assets/Stillshot.png" alt="Stillshot logo" width="96">

# Stillshot

Stillshot is an MIT-licensed screenshot editor for macOS and Windows. Both versions use the same Rust editor and store images locally.

[![Download Stillshot for macOS (.dmg)](https://img.shields.io/badge/macOS-Download%20DMG-ff9f66?style=for-the-badge)](https://github.com/elfekyjr/stillshot/releases/download/v2.1.2/Stillshot-2.1.2.dmg)
[![Download Stillshot for Windows (.exe)](https://img.shields.io/badge/Windows-Download%20Installer-ff9f66?style=for-the-badge)](https://github.com/elfekyjr/stillshot/releases/download/v2.1.2/Stillshot-2.1.2-Windows-x64-Setup.exe)

[Release notes and SHA-256 checksums](https://github.com/elfekyjr/stillshot/releases/tag/v2.1.2) · [Browse the exact v2.1.2 source](https://github.com/elfekyjr/stillshot/tree/v2.1.2)

## Screenshots

| Capture workspace | Annotated screenshot |
| --- | --- |
| ![Rust version of Stillshot ready to capture](docs/screenshots/rust-capture.png) | ![Rust version of Stillshot editing a sample screenshot with an arrow and box](docs/screenshots/rust-editor.png) |

These images show the shared Rust interface running on macOS.

## Install

### macOS 13 or later

1. Open the DMG and run **Install Stillshot**. The universal build includes Apple Silicon and Intel binaries. You can also drag **Stillshot** and **Uninstall Stillshot** to Applications in Finder.
2. The DMG contains ad hoc signed apps without Apple notarization or a Developer ID certificate. If Gatekeeper blocks an app you intentionally downloaded from this repository and verified, try opening it once, then use **System Settings → Privacy & Security → Open Anyway** if macOS offers it. [Apple's Gatekeeper instructions](https://support.apple.com/en-us/102445)
3. On first capture, Stillshot minimizes before requesting screen access. Allow Stillshot in **System Settings → Privacy & Security → Screen & System Audio Recording**, reopen it, then retry capture.

### Windows 10 or 11, x64

1. Run the x64 MSI and approve the Windows administrator prompt. Windows Installer places Stillshot in **Program Files**, creates a Start menu shortcut, and registers it in **Settings → Apps → Installed apps**. If the old per-user copy remains, quit it and use **Remove old install** in the new app. This keeps your existing library.
2. The installer has no Authenticode certificate. Microsoft Defender SmartScreen may show an unfamiliar-app warning. Verify the download against the release checksum. If you trust the download and your device policy permits it, select **More info → Run anyway** if offered. Keep Defender and Smart App Control enabled. [Microsoft's SmartScreen documentation](https://learn.microsoft.com/windows/apps/package-and-deploy/smartscreen-reputation)

On macOS, compute the file's hash with `shasum -a 256 Stillshot-2.1.2.dmg`. On Windows, use `Get-FileHash .\Stillshot-2.1.2-Windows-x64-Setup.exe -Algorithm SHA256` in PowerShell. Compare the result with `SHA256SUMS.txt` on the release.

## Capture and edit

- Capture a region, a window, or the primary display. Add a 3-, 5-, or 10-second delay.
- Open or paste images. Add arrows, boxes, ovals, freehand lines, highlights, text, and numbered steps.
- Crop, pixelate, or redact an area. For sensitive text, choose **Redact**, which replaces the selected pixels with opaque black.
- Undo, redo, and zoom. The local library saves edits automatically.
- Copy images or export PNG, JPEG, and TIFF.
- Choose **Capture → Stitch scrolling screenshots** to join 2–32 overlapping screenshots in filename order. Use the same capture width and exclude fixed headers or footers.

On Windows, drag over the preview to confirm a region capture. Cancel with Esc and the uncropped preview is discarded without saving. Windows window selection shows visible titled windows; some protected content cannot be captured. Capture hotkeys work while Stillshot is active. There is no screen recording.

## Uninstall

Quit Stillshot before uninstalling. On macOS, run **Uninstall Stillshot** in Applications. On Windows, remove **Stillshot** from **Settings → Apps**. On macOS, the uninstaller removes the app and local library after confirmation. The Windows MSI uninstaller removes the program and Start menu shortcut. The Windows screenshot library and exported images remain on disk.

## Storage and security

The library uses `~/Library/Application Support/Stillshot/Library` on macOS and `%LOCALAPPDATA%\Stillshot\Library` on Windows. Imports enforce a 128 MiB input limit, a 40-megapixel limit, and a maximum of 24,000 pixels per side. The editor caps undo history, writes image saves atomically, and rejects a library directory redirected via a symlink or reparse point. Stillshot does not upload screenshots, collect analytics, or require administrator access for its normal capture and editing workflow.

## Build and test

The application, installers, and packaging driver are written in Rust. Use stable Rust 1.89 or newer and the checked-in Cargo lockfile.

```sh
cargo test --locked --manifest-path rust/Cargo.toml
cargo run --locked --manifest-path rust/Cargo.toml
```

On macOS, install the `aarch64-apple-darwin` and `x86_64-apple-darwin` Rust targets and Apple's Command Line Tools, then run `cargo run --locked --manifest-path rust/Cargo.toml --bin package -- mac-dmg build/Stillshot.dmg`.

On Windows with the MSVC Build Tools and WiX Toolset 3, run `cargo run --locked --manifest-path rust/Cargo.toml --bin package -- windows build/Stillshot-Windows-x64.msi`. Run RustSec with `cargo audit` from `rust`.

The automated tests cover bounded image decoding, editing, history, stitching, export, and library writes. Live capture, clipboard integration, and installation should also be checked on each target OS. See [LICENSE](LICENSE) for redistribution terms.

For a live Windows check, run `cargo test --locked windows_live -- --ignored --test-threads=1 --nocapture` from `rust` in a disposable Windows desktop session. The tests replace the clipboard with synthetic images. They verify window, display, and region capture against a synthetic window without saving screenshots.

Each shipped fix gets a new patch version and Git tag. Update the Cargo version and lockfile, macOS bundle versions, Windows installer version, and release download links together.
