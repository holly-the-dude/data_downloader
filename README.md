# Library USB Downloader

A Rust/Tauri content manager for **Windows, macOS, and Linux**. Open the binary
from a Library USB stick, select its root folder, and use your computer's internet
connection to add content. The host computer does not need Python, Rust, Node,
Podman, or a running Pi to use the application.

The interface shares the Pi downloader's CSS and content layout. This directory
is self-contained and can be moved into its own repository. Copy the compiled application folders onto the USB; the running app does not
depend on a Creator repository or its playbooks.

## Features

| Catalog | USB destination | Verification |
| --- | --- | --- |
| Project N.O.M.A.D. regional PMTiles | `maps/pmtiles` | Exact length, Git LFS SHA-256, PMTiles header |
| Kiwix ZIM Library | `wiki` | OPDS search/language/collection/edition filters; exact Metalink size and SHA-256; ZIM header |
| StreetZim maps | `wiki` | Internet Archive metadata size/MD5; ZIM header |
| Geofabrik US routing extracts | `maps/osm` | Exact size, MD5, OSM PBF header; compatible routing receipts and next-startup selection |
| Survivor Library category ZIPs | `library/<category>` | PDF-only extraction, path validation and ZIP CRCs; no upstream checksum is advertised |

- Sequential downloads, progress, cancellation and retry/resume. Range offsets
  and sizes are checked, then the entire completed file is verified. Downloads
  without a checksum require a server validator to resume; otherwise they restart.
- Saved catalog and job history on each USB under `.library-downloader`.
  Interrupted network transfers remain retryable after reopening; extraction or
  publication failures can require a fresh transfer. Local imports must be
  selected again; arbitrary saved host file paths are never reopened automatically.
- Native file and folder imports into music, data, or ebook destinations. ZIPs
  expand beside the original path; every imported entry is staged and CRC-checked
  before publication. Existing files are kept and failures roll back this batch.
  Folder symlinks/special files are rejected; empty folders and OS metadata files
  such as `.DS_Store`, `._*`, and `__MACOSX` are skipped.
- Writable-drive detection, capacity checks, free-space reserve, no-overwrite
  publication, drive identity checks, and a lock against concurrent instances.
- Offline imports/cloning; background connectivity checks and catalog refresh
  after reconnection. A failed catalog retains previously cached entries.
- **Desktop drive cloning**, including bootable Pi SD cards: scan external
  physical disks, protect system/app/content destinations, confirm the exact
  destination, elevate a separate helper, unmount, copy the whole device, flush,
  and read back SHA-256. See [cloning](docs/CLONING.md).

Routing choices take effect when the USB returns to the Library and the Library
starts. New ZIMs/content may likewise require a Library restart to refresh readers.
The desktop app does not reboot your personal computer or invoke Pi services.

## Binaries first

See [BUILD.md](docs/BUILD.md) for complete compiler setup, including the exact
Windows Visual Studio Build Tools workload and SDK. Once prerequisites are
installed, the portable-release commands are:

```text
Windows: npm run release -- --target x86_64-pc-windows-msvc
macOS:   npm run release -- --target universal-apple-darwin
Linux:   npm run release
```

`npm run build` remains available for the raw Tauri outputs you already used.
`npm run release` additionally collects just binaries, a runtime readme, license,
and SHA-256 manifests into `dist/portable/Downloader/<platform>/` and creates an
archive in `dist/releases/`. Windows can optionally include a fixed WebView2
runtime. No source/compiler files are included in the portable tree.

Extract the per-platform archives together to form one `Downloader/` folder:

```text
Downloader/
  Windows-x86_64/Library-Downloader.exe
  macOS-universal/Library USB Downloader.app
  Linux-x86_64/Library-Downloader.AppImage
  Linux-arm64/Library-Downloader.AppImage
  manifest.Windows-x86_64.json
  manifest.macOS-universal.json
  manifest.Linux-x86_64.json
  manifest.Linux-arm64.json
```

Windows needs WebView2, either installed or included in its platform folder.
macOS uses its system webview. Linux AppImages bundle application libraries but
still need a compatible desktop/graphics stack and may need FUSE. Linux cloning
also needs the host's PolicyKit/pkexec. exFAT is suitable for shared content and
large files. If a USB is mounted `noexec`, copy the app onto the computer and
select the USB inside it. OS signing/security prompts still apply to unsigned
personal builds.

The `.github/workflows/desktop-release.yml` file is ready to use when this
application directory becomes its own repository. It produces downloadable
artifacts without publishing a release. No Creator playbooks are changed.

Raw Tauri outputs can also be copied manually to the USB. The release collector
is optional; its manifests provide a record of the binary checksums.

## Run and verify source

```sh
npm ci
npm run dev
npm test
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets --features desktop -- -D warnings
```

Optional live catalog/metadata probe, without fetching content archives:

```sh
cargo run --locked --manifest-path src-tauri/Cargo.toml --example catalog_probe -- all --resolve
```

A single source name (`maps`, `streetzim`, `routing`, `wiki`, `survivor`) can replace
`all`. Unit/UI tests use temporary files or mocked IPC and never clone real disks.
Actual USB, clone, and desktop acceptance testing is still needed on each OS.

## Storage behavior

A selected root must contain `wiki` and `maps`, or `library` and `music`. Detection
recognizes the layout, not proof that the folder is removable. Confirm its path.
The app creates `.library-downloader-drive` for identity, `.library-downloader.lock`
for coordination, and `.library-downloader/` for history, staging, and partials.

On macOS/exFAT and other filesystems without exclusive rename/hard links, final
publication uses an exclusive create followed by a verified copy. This can need
an additional file's worth of space. Errors/cancellation remove that incomplete
copy; forced termination or unplugging during publication can leave an incomplete
final file. Remove it before retrying. Existing names are treated as present and
are not automatically reverified. Finish/cancel work, close the app, then safely
eject; avoid killing the process or unplugging during writes/extraction.

Catalog discovery reads listings, not content archives. Exact metadata resolves
before transfer. Sources, URLs, and availability can change independently.
Survivor Library uses the OS TLS backend for IIS compatibility, retaining normal
certificate/hostname validation; other catalogs use rustls.

Application source follows [BSD 2-Clause](LICENSE). Content licenses are separate.
Thanks to Project N.O.M.A.D. Maps/Pendia, Protomaps, OpenStreetMap contributors,
Kiwix and its content publishers, StreetZim, Internet Archive, and Rocky at
Survivor Library. Keep the relevant content attribution and license notices when
redistributing downloaded material.
