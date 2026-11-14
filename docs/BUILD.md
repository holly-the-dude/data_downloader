# Compile and collect the binaries

Build **on the target operating system**. Adding a Rust target installs Rust's
standard library; it does not install the Microsoft linker, Windows SDK, Xcode,
or another OS's native GUI libraries. The supplied cross-container recipe is a
separate advanced path for building Linux x86-64 on ARM64.

Build from a local disk where possible. A source checkout on a USB/shared mount
can cause slow builds or compiler archive errors. `CARGO_TARGET_DIR` can move the
build output to a local filesystem; the release collector discovers that directory
through Cargo metadata instead of assuming `src-tauri/target`.

Use Node.js 22 (or compatible newer LTS) with npm, current stable Rust (the CI
workflow pins 1.100.0), and the OS prerequisites below. Run commands from this
application's root, containing `package.json` and `src-tauri/`.

## Windows x86-64

### One-time tools — on the builder only

1. Install [Node.js](https://nodejs.org/) and [Rust/rustup](https://rustup.rs/).
2. Download **Visual Studio Build Tools** (`vs_BuildTools.exe`) from
   [Microsoft](https://visualstudio.microsoft.com/visual-cpp-build-tools/).
3. In the installer select **Desktop development with C++**. Keep the recommended
   components, specifically **MSVC C++ x64/x86 build tools** and a **Windows 10 or
   Windows 11 SDK**. Toolset labels vary by Visual Studio release; use its current
   supported x64/x86 tools. The full Visual Studio IDE is not required.
4. Install the [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)
   if this build/test machine does not already have it.
5. Close/reopen the terminal. If linker discovery fails, use **Developer PowerShell
   for Visual Studio** from the Start menu.

Optional installation command, from an administrator PowerShell in the folder
containing the downloaded installer:

```powershell
Start-Process -FilePath .\vs_BuildTools.exe -ArgumentList '--wait --passive --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended' -Wait
```

This installs the C++ workload with recommended components. Check the installer
summary for the x64/x86 toolset and Windows SDK. See Microsoft's
[command-line installer documentation](https://learn.microsoft.com/visualstudio/install/use-command-line-parameters-to-install-visual-studio)
and [workload/component list](https://learn.microsoft.com/visualstudio/install/workload-component-id-vs-build-tools).

### Build

In a normal or Developer PowerShell:

```powershell
rustup default stable-x86_64-pc-windows-msvc
rustup target add x86_64-pc-windows-msvc
node --version
cargo --version
npm ci
npm run build -- --target x86_64-pc-windows-msvc
```

The raw executable is normally:

```text
src-tauri/target/x86_64-pc-windows-msvc/release/library-usb-downloader.exe
```

For the binary-only USB folder, manifest, and zip archive instead:

```powershell
npm run release -- --target x86_64-pc-windows-msvc
```

Outputs:

```text
dist/portable/Downloader/Windows-x86_64/Library-Downloader.exe
dist/releases/library-downloader-0.2.0-Windows-x86_64.zip
```

The application's `.cargo/config.toml` requests a static C runtime for MSVC
release targets. The target computer still needs WebView2, but does not need
Visual Studio Build Tools, Rust, Node.js, or npm.

For an offline machine without installed WebView2, download and extract the
matching-architecture **Fixed Version WebView2 Runtime** from Microsoft. Point
at the directory directly containing `msedgewebview2.exe` before collecting:

```powershell
$env:LIBRARY_WEBVIEW2_DIR = 'C:\path\to\extracted-fixed-runtime'
npm run release -- --target x86_64-pc-windows-msvc
```

The collector includes `WebView2Runtime/` beside the executable. The app detects
it at startup. Keep that whole folder; a raw `.exe` alone does not carry it.

Common problems:

- `link.exe` missing / `LNK1104` / Windows SDK libraries missing: repair the C++
  workload and SDK, then reopen Developer PowerShell. `rustup target add` alone
  cannot fix missing Microsoft build tools.
- Wrong `link.exe`: in Developer PowerShell, `where.exe link` should find the
  Microsoft linker, not an unrelated Git/MSYS utility.
- `cl.exe` missing when compiling a C dependency: verify the x64/x86 C++ tools.
- `CARGO_TARGET_DIR` on a slow/unsupported mount: choose a local directory, e.g.
  `$env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\LibraryDownloader\build"`.

## macOS — Intel and Apple Silicon universal app

Install Xcode Command Line Tools, Node.js/npm, and Rust:

```sh
xcode-select --install
rustup target add aarch64-apple-darwin x86_64-apple-darwin
npm ci
npm run build -- --target universal-apple-darwin
```

The app bundle is normally:

```text
src-tauri/target/universal-apple-darwin/release/bundle/macos/Library USB Downloader.app
```

For a portable folder, manifest, and zip:

```sh
npm run release -- --target universal-apple-darwin
```

Use `npm run release` without `--target` for the current Mac architecture only.
Keep the complete `.app`, including `Contents/`; do not copy just its internal
Mach-O executable. macOS already supplies the system webview, so WebKitGTK and
Visual Studio are not Mac build requirements. The exFAT publication fallback
is part of this source; rebuilding includes the earlier USB selection fix.

Public distribution may need Developer ID signing/notarization; personal unsigned
builds can trigger macOS security prompts. See [Tauri macOS distribution](https://v2.tauri.app/distribute/macos-application-bundle/).

## Linux — x86-64 or ARM64

Debian/Ubuntu-family build prerequisites:

```sh
sudo apt update
sudo apt install build-essential curl pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev libssl-dev libdbus-1-dev librsvg2-dev patchelf file
```

Fedora/RHEL-family build prerequisites (an enabled repository must provide
WebKitGTK 4.1):

```sh
sudo dnf install gcc gcc-c++ make pkgconf-pkg-config gtk3-devel webkit2gtk4.1-devel libsoup3-devel openssl-devel librsvg2-devel patchelf file
```

Then, with Rust and Node.js/npm installed:

```sh
npm ci
npm run build:linux:installers
npm run release
```

`build:linux:installers` produces `.deb` and `.rpm`. `release` produces the portable
AppImage tree, manifest, and tar archive. Neither command builds another CPU
architecture automatically. See [Linux packaging](../packaging/linux/README.md)
for Debian 12 containers and the ARM64-to-x86-64 cross recipe.

To put build output on a local disk:

```sh
mkdir -p "$HOME/.cache/library-downloader-build"
export CARGO_TARGET_DIR="$HOME/.cache/library-downloader-build"
npm run release
```

For broad compatibility, build on the oldest supported baseline. The supplied
Debian 12 container declares glibc >= 2.36, suitable for Debian 12/Pi OS Bookworm
and newer compatible systems, including Ubuntu 24.04/Mint 22. A newer workstation
build can require newer libraries. AppImages still need compatible host graphics,
a desktop session, and possibly FUSE. Desktop cloning needs PolicyKit/pkexec.

## Collect all platforms without distributing the source

Run the release command on each builder. Each archive contains a `Downloader/`
root and platform-specific manifests, so they can be extracted together without
overwriting other platforms. Keep each `.sha256` file alongside its archive to
verify transfer/download integrity.

When this folder becomes a new repository, use its included
`.github/workflows/desktop-release.yml`; all paths are relative to the standalone
repository. Windows/macOS build natively; Linux uses native
x86-64 and ARM64 runners with the Debian container. The workflow uploads artifacts
only; it does not publish releases. It has not been run as part of this change.

The UI/core tests and compilation checks are separate from release builds.
Verify new binaries on each target OS, especially disk discovery, safe unmount,
UAC/administrator prompts, and a clone to a **spare** disk before distribution.

Official reference: [Tauri build prerequisites](https://v2.tauri.app/start/prerequisites/).
