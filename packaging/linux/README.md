# Linux installers

The application can be packaged for all three requested Linux groups:

| Computer | Debian / Ubuntu / Mint / Raspberry Pi OS | Fedora / RHEL |
| --- | --- | --- |
| Intel / AMD 64-bit | amd64 `.deb` | x86_64 `.rpm` |
| ARM64 / Raspberry Pi with 64-bit OS | arm64 `.deb` | aarch64 `.rpm` |

These are separate architecture builds, not a single universal Linux executable.
32-bit Raspberry Pi OS is not supported by these builds. A desktop session is
required; the installer does not add a desktop environment to a headless Pi.

## Does WebKitGTK need installing?

For a normal native installation, **yes**: the application uses the system's
GTK3 and WebKitGTK 4.1 runtime. The package declares its runtime dependencies.
Install through `apt` or `dnf` so the package manager can fetch them. End users
do not need the development headers, Rust, Node.js, or npm.

```sh
# Debian / Ubuntu / Mint / Raspberry Pi OS: use the matching architecture file.
sudo apt install ./Library\ USB\ Downloader_0.2.0_arm64.deb

# Fedora / RHEL: use the actual matching filename produced by the build.
sudo dnf install ./Library\ USB\ Downloader-0.2.0-1.aarch64.rpm
```

The filenames above are examples; use the actual artifact filename. Do not use
`dpkg -i` or `rpm -i` alone if you want automatic dependency installation. Internet
access, or a configured local package repository, is needed for missing packages.
Some enterprise distributions require an additional repository providing
`webkit2gtk4.1`; the installer does not enable third-party repositories itself.
Debian 12 / Raspberry Pi OS Bookworm, Ubuntu 24.04 / Mint 22, and newer systems providing
WebKitGTK 4.1 are the intended baseline for the container builds, subject to
real-machine acceptance testing. Fedora/RHEL also need compatible system
libraries and WebKitGTK 4.1; this is not a promise of support for every release.

Installing adds the application to the computer's desktop app menu. Launch it,
then select the Library USB folder. Content still goes onto the USB. Removing
the application with the package manager does not remove the USB's content.

For the original **run from the USB** experience, use the AppImage instead of
installing a package:

```sh
npm run build:linux:usb
```

AppImages bundle application libraries, including the webview stack; they still
depend on compatible host facilities such as the kernel, libc, graphics stack,
and potentially FUSE. They must be built and tested for each architecture. A
USB mounted with `noexec` may require copying the app to the host before launch.

## Build natively

Install Rust, Node.js/npm and the [Tauri Linux build prerequisites](https://v2.tauri.app/start/prerequisites/#linux).
From the `data_downloader_cross_platform` directory:

```sh
npm ci
npm run build:linux:installers
```

This produces release `.deb` and `.rpm` packages under:

```text
src-tauri/target/release/bundle/deb/
src-tauri/target/release/bundle/rpm/
```

The architecture is the build machine's architecture. Setting a Rust `--target`
alone does not supply the other architecture's native WebKit/GTK toolchain.
Build on an older baseline system for broad compatibility. A package built
directly on a newer RHEL workstation is a local test build and may require newer
libc/GTK versions than Debian 12. The installer build script adds the builder's
glibc version to the package dependencies so a newer build cannot silently
install on a system with an older libc. The baseline Debian 12 builds declare
glibc 2.36 or newer; older Ubuntu/Mint versions need their own older-baseline build.

## Reproducible baseline builds for both architectures

`Containerfile` builds in Debian 12, runs the core/frontend tests, and exports
both installer formats plus `SHA256SUMS`. It pins Rust 1.100.0 and uses the
committed Cargo/npm lockfiles. Debian system package revisions follow its
configured repositories, so builds are not byte-for-byte reproducible.

On the respective native build machine, from the application directory:

```sh
# Intel / AMD host
docker buildx build --platform linux/amd64 \
  -f packaging/linux/Containerfile --output type=local,dest=dist/linux-x86_64 .

# ARM64 host
docker buildx build --platform linux/arm64 \
  -f packaging/linux/Containerfile --output type=local,dest=dist/linux-arm64 .
```

Cross-architecture container builds require separately configured emulation and
can be slow. Prefer native builders.

An ARM64 builder can also produce x86-64 installers without emulation using the
included cross-build recipe. It adds the x86-64 compiler, runtime libraries,
headers, and pkg-config metadata; it does not run x86-64 application code:

```sh
podman build --target build -t localhost/library-downloader-linux-arm64-build \
  -f packaging/linux/Containerfile .
podman build -t localhost/library-downloader-linux-x86_64 \
  -f packaging/linux/Containerfile.cross-x86 .
```

The final cross-build image contains only the `.deb`, `.rpm`, and checksum file.
Export them from a stopped container:

```sh
podman create --name library-downloader-export localhost/library-downloader-linux-x86_64 /noop
mkdir -p dist/linux-x86_64
podman cp library-downloader-export:/ - | tar --no-same-owner -xf - -C dist/linux-x86_64
podman rm library-downloader-export
```

Cross-built x86-64 packages still need execution testing on an Intel/AMD machine.

The repository's **Library USB Downloader Linux installers** GitHub Actions
workflow provides separate native x86-64 and ARM64 jobs. Run it manually from
the Actions page after the source changes are pushed. Download the two artifact
archives; each contains `.deb`, `.rpm`, and checksum files. It does not publish
a release or upload container images. The ARM64 runner must be available to the
repository's GitHub plan. The workflow has been prepared locally; it has not
been executed as part of this workspace build.

## Verify before distribution

Inspect package architecture/dependencies, install on a matching test machine,
launch the app, import one local file, and complete one checksum-verified map
download onto a spare exFAT Library drive. Verify cancellation and safe removal.
Package creation alone does not establish compatibility with all distributions.
