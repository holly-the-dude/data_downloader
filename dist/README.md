> These are earlier 0.1.0 preview artifacts. The current 0.2.0 source has additional features and fixes; create fresh binaries with `npm run release` as described in `docs/BUILD.md`.

# Linux preview installers — 0.1.0

Built November 13, 2026, against Debian 12 with a declared glibc minimum of 2.36.
These contain the first milestone: regional PMTiles downloads and local file
imports. Other catalog tabs are marked as coming later.

| Linux computer | Debian / Ubuntu / Mint | Fedora / RHEL |
| --- | --- | --- |
| Intel / AMD 64-bit | [amd64 .deb](linux-x86_64/Library%20USB%20Downloader_0.1.0_amd64.deb) | [x86_64 .rpm](linux-x86_64/Library%20USB%20Downloader-0.1.0-1.x86_64.rpm) |
| ARM64 / 64-bit Raspberry Pi OS | [arm64 .deb](linux-arm64/Library%20USB%20Downloader_0.1.0_arm64.deb) | [aarch64 .rpm](linux-arm64/Library%20USB%20Downloader-0.1.0-1.aarch64.rpm) |

Use the package matching your OS and architecture. Install with `sudo apt install
./filename.deb` or `sudo dnf install ./filename.rpm` so dependencies, including
WebKitGTK 4.1, can be installed automatically. Quote filenames containing spaces.
These packages install the application on the computer; select the Library USB
as the content destination after launch.

Intended Debian-family baseline: Debian 12, 64-bit Raspberry Pi OS Bookworm,
Ubuntu 24.04 / Mint 22, and newer compatible releases. Fedora/RHEL need glibc
2.36 or newer and a configured repository supplying `webkit2gtk4.1` and GTK3.
32-bit OSes are not supported by these builds.

Validation: backend/frontend tests passed in the Debian 12 builder. The ARM64
`.deb` installed successfully in a disposable Debian container. x86-64 packages
were cross-compiled with matching Debian target libraries. Desktop launch,
USB transfer, and installation testing across real distributions remain to be
completed. Each architecture folder includes `SHA256SUMS`.

Rebuild instructions: [Linux packaging](../packaging/linux/README.md).
