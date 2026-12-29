# LarpStudio Web Edition

LarpStudio Web is the browser edition of the Studio codebase. It reuses the existing Rust + WebAssembly editor, Roblox place engine, Luau runtime, physics and wgpu renderer. The iOS IPA and the previous console-foundation branch are separate and are not modified by this website project.

## What is included

- Full Rustudio Web editor branded as LarpStudio.
- WebAssembly + WebGPU, with the existing WebGL2 fallback path.
- Browser-friendly performance defaults: automatic graphics quality, 50% 3D render resolution, medium shading detail, SSAO off, reduced shadows and grass, bloom off, and low-latency presentation.
- Adaptive Web quality starts at the lowest rendering tier, aims toward a 16.67 ms frame budget and gradually raises detail only when measured rendering headroom allows it.
- Xbox / PlayStation / Bluetooth gamepad support in browsers through the Gamepad API:
  - A / Cross: activate
  - B / Circle: back
  - X / Square: undo
  - Y / Triangle: redo
  - View / Create: cycle focus
  - Menu / Options: back
  - D-pad: arrow keys
  - Left stick: WASD
- Existing keyboard, mouse and touch controls are preserved.
- Progressive Web App metadata for installing the site from a supported browser.

## Performance profile

The first browser session uses the conservative profile unless the user already has a saved preference or sets an explicit environment override in a self-hosted build. The editor's Studio Settings still allow changing graphics quality, render resolution, shading detail, shadows, grass, bloom and presentation mode.

The 50% 3D resolution preset renders one quarter of the 3D pixels while leaving editor UI text at normal display resolution. This trades some viewport sharpness for lower GPU fill cost. The automatic quality ladder starts low on Web and can step up when the frame-time samples show headroom.

This is a performance-oriented baseline, not a promise of 60 FPS on every device. Large places, complex meshes, many active scripts, CPU limits, browser throttling and GPU drivers can still constrain frame rate. Real browser-device benchmarks are required before claiming a specific FPS gain.

## Build locally

Requirements: Rust stable, the `wasm32-unknown-unknown` target, Trunk 0.22.2, Binaryen (`wasm-opt`), Brotli, Node.js 20+, Python 3, and wasi-sdk 34.0 (for the Luau WebAssembly build).

```sh
rustup target add wasm32-unknown-unknown
cargo install trunk --locked --version 0.22.2
python3 scripts/build-web-bundle.py --fetch --out-dir web
WASI_SDK_PATH="$HOME/.local/wasi-sdk" scripts/build-web-release.sh
```

Serve the generated `dist/` folder with a static HTTP server that serves WASM with an appropriate MIME type. For the full local server (including optional Roblox proxy endpoints), see [docs/WEB.md](docs/WEB.md).

## Build artifact

The `LarpStudio Web Edition` GitHub Actions workflow builds the WebAssembly site and uploads `LarpStudio-Web-Edition.zip`. The archive contains static site assets; it can be hosted on a static host that supports WebAssembly MIME types and Brotli/Gzip precompressed assets.

## Console browsers

The page retains the upstream Xbox Edge GPU workaround and caps the Xbox Edge backing surface. The browser Gamepad API adds controller shortcuts on browsers that expose connected controllers. Xbox / PlayStation browser support is browser-only; it is not a native console executable and does not imply official console certification.

## Known limitations

- The controller layer is a browser key-input adapter. It does not provide complete console-style pointer emulation, virtual keyboard, or every Studio action.
- The WASM application is currently predominantly single-threaded. Cross-origin-isolated WebAssembly worker parallelism is a separate future optimization and requires validation against Roblox asset and proxy loading.
- The website is not deployed to a public domain by this workflow; it produces a verified static-site artifact for hosting.
- The LarpStudio iOS IPA workflow and its signing requirements remain unchanged.

## License

This work remains derived from Rustudio and preserves its GPL-3.0-only licensing and attribution. It is not affiliated with Roblox, Microsoft or Sony.
