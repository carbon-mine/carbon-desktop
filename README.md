<!-- SPDX-License-Identifier: MPL-2.0 -->

<div align="center">
  <h1>Carbon Desktop</h1>
  <p><strong>A native Minecraft Java launcher in development for Windows, Linux, and macOS.</strong></p>
  <p>Organize local instances, review what each version needs, and prepare its game files and Java runtime from one desktop workspace.</p>
  <p>
    <a href="#quick-start">Quick start</a> ·
    <a href="#what-you-can-do">Features</a> ·
    <a href="https://carbon-mine.github.io/carbon-desktop/docs/">Documentation</a> ·
    <a href="#project-status">Project status</a> ·
    <a href="LICENSE">MPL 2.0</a>
  </p>
</div>

<p align="center">
  <img src="docs/images/gpui-home.png" width="880" alt="Carbon Desktop Home showing recent instances and the selected instance in a wide window">
</p>
<p align="center"><em>Home in the GPUI fallback, captured from the seeded native GPUI build.</em></p>

## What you can do

- **Organize your instances.** Create, edit, and clone vanilla profiles. Search the local library, set memory and starting window size, and open an instance’s private game folder.
- **Review and prepare an installation.** Review the download size first, then fetch the version’s game files directly from Mojang and install a matching Eclipse Temurin JDK in Carbon’s application storage. Follow progress, cancel, or verify prepared files offline.
- **Import a local modpack.** Review a Modrinth `.mrpack` before creating its own instance. Carbon copies the reviewed overrides and records any loader or dependencies still required.
- **Use a desktop workspace.** The library and selected instance sit side by side in wide windows. At narrow widths, select an instance to open its details. The GPUI edition has native file pickers, keyboard navigation, and System, Light, and Dark appearance settings.

### Library workspace

<p align="center">
  <img src="https://carbon-mine.github.io/carbon-desktop/library-wide.png" width="860" alt="Carbon Desktop library showing local instances in a wide window">
</p>
<p align="center"><em>A wide library view, captured automatically from the latest protected <code>main</code> build. See <a href="docs/readme-screenshots/README.md">README screenshots</a> for the pipeline, and the published <code>manifest.json</code> for the capture commit it came from.</em></p>

<p align="center">
  <img src="https://carbon-mine.github.io/carbon-desktop/library-compact.png" width="506" alt="Carbon Desktop library list in a compact window">
</p>
<p align="center"><em>Search and select an instance in a narrow window.</em></p>

<p align="center">
  <img src="https://carbon-mine.github.io/carbon-desktop/instance-compact.png" width="506" alt="Carbon Desktop selected instance details in a compact window">
</p>
<p align="center"><em>Review setup for the selected instance in a narrow window.</em></p>

*Compact screenshots are captured from the same protected `main` build, with the previously bundled `docs/images/gpui-*.png` screenshots kept in the repository if the published images are unavailable.*

## Quick start

### Tauri and Svelte

Install Bun, stable Rust and the [native prerequisites](docs/ci.md) for your platform. Windows uses WebView2 and Linux uses WebKitGTK 4.1. From the checkout root, open the temporary sample library with

```sh
bun install --frozen-lockfile --ignore-scripts
bun run desktop:review
```

Use `bun run desktop` for your own library. Both commands build the frontend before running the default Cargo package. On first use you can start fresh or confirm a one-time copy from GPUI. Sign in again after copying. The libraries remain separate. Read the [rollback instructions](docs/implementation.md#default-launcher-and-rollback) before switching back.

### GPUI fallback

Use a stable Rust toolchain. On Windows, install the MSVC C++ build tools and Windows SDK. On Windows x64, a JDK with `javac` enables the optional protected Java sample. On Linux, use a graphical session with Vulkan support and install the C toolchain, `pkg-config`, and OpenSSL, fontconfig, FreeType, XCB, and XKB development libraries.

On macOS, install Xcode with its Metal compiler and CMake. The [CI guide](docs/ci.md) lists the native prerequisites and toolchain versions for each target.

From this repository, run:

```sh
cargo run --locked -p carbon-desktop-gpui -- --comparison-review
```

The comparison flag opens a temporary library with sample profiles. Run without the flag to keep changes in your normal Carbon Desktop library.

Select an instance, then choose **Review install** to inspect its download plan. **Install instance** prepares the reviewed files and the required JDK. **Verify game files** checks the result offline.

## Project status

Carbon Desktop is a development preview. Vanilla setup and offline verification are available. The Play action leads to setup and account requirements. Protected Minecraft launch, authenticated multiplayer, and full mod-loader installation are still in development. Microsoft sign-in requires an approved application registration.

The [standalone acceptance matrix](docs/acceptance-matrix.md) defines the operating-system journeys, evidence rules and gate blockers. It records fixture and negative coverage where it exists and marks unimplemented or host-dependent rows as blocked rather than inferred as passing.

The project targets x64 and ARM64 on all three operating systems. The current managed JDKs and private game installations support Windows x64 and Linux x64. macOS and ARM64 are build targets while their runtime setup and gameplay are in development. See the [CI matrix](docs/ci.md) and [runtime qualification](docs/runtime.md).

On macOS, GPUI's File and View menus and native accessibility adapter are still pending. Interactive macOS qualification remains open.

Shared Rust code owns [profiles](crates/profiles), [Java runtime preparation](crates/runtime), [vanilla installation](crates/vanilla), and [pack import](crates/pack).

See the [Carbon Desktop Privacy Policy](PRIVACY.md) and [Terms of Service](TERMS.md).

## License

Carbon Desktop source is available under the [Mozilla Public License 2.0](LICENSE). Bundled and inherited material retains its own license and notices. See the [third-party notices](third_party) and [inherited design assets](design-system/inherited).
