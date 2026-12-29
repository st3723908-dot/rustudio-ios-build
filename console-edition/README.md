# LarpStudio Console Edition

A separate console-focused application layer for LarpStudio, targeting Xbox Series X|S and PlayStation 5.

This project lives on the `console-edition` branch under `console-edition/`. It does not modify the iOS application or its release workflow.

## Current status

**Foundation / host-test stage — not a console build.**

The upstream Rustudio codebase already has a browser build and Xbox Edge-specific GPU fallback logic. That is useful for browser access, but it is not a native Xbox or PlayStation application. This project is the native-console track.

The first deliverable establishes a platform-neutral controller input contract and tests it on a normal Rust toolchain. Actual console launch, graphics, storage, account, suspend/resume, packaging and certification adapters must be implemented against authorized platform SDKs.

## Architecture

- `input/`: platform-neutral controller semantics, dead zones, focus navigation and repeat handling.
- `platform/xbox/`: reserved for the licensed Xbox GDK / GDKX adapter.
- `platform/playstation/`: reserved for the authorized PlayStation SDK adapter.
- `app/`: console-first Studio shell and integration with the shared Rustudio engine.
- `tests/`: deterministic input and navigation tests.

Platform SDK headers, libraries, credentials, private documentation and proprietary build artifacts must never be committed here.

## Controller layout

| Action | Xbox | PlayStation |
|---|---|---|
| Confirm / activate | A | Cross |
| Back / cancel | B | Circle |
| Context action | X | Square |
| Secondary action | Y | Triangle |
| Navigate | D-pad / left stick | D-pad / left stick |
| Camera orbit | Right stick | Right stick |
| Quick panel | View | Create / platform-approved mapping |
| Menu | Menu | Options |

The adapter translates native controller reports into semantic actions. The Studio UI must not depend directly on Xbox or PlayStation button names.

## Host tests

From the repository root:

```sh
cargo test --manifest-path console-edition/Cargo.toml
```

These tests validate only the shared input layer. They do not validate a console SDK, console graphics driver, retail package, or physical console.

## Native console access required

- **Xbox:** Microsoft partner onboarding, NDA, licensed Xbox GDK with Xbox Extensions (GDKX), and an authorized dev kit / approved development environment. Microsoft documents that the console-specific extensions are restricted to licensed partners. See [Xbox partner onboarding](https://docs.xbox.com/home/onboarding) and [Series X|S native development](https://docs.xbox.com/paths/series-xs/overview).
- **PlayStation:** acceptance into [PlayStation Partners](https://partners.playstation.net/) and access to the applicable confidential SDK, documentation, and approved test hardware.

Until those permissions exist, CI can run host-side tests but cannot produce authorized console packages.

## Product goals

1. Controller-first navigation at 10-foot viewing distance.
2. Readable, scalable UI with safe-area handling.
3. Fast project open/save and robust recovery.
4. Controller-friendly Explorer, Properties, Output, Toolbox and Script Editor.
5. Touch/mouse-independent workflows, including on-screen text entry.
6. Shared Roblox project format, Luau runtime, rendering and physics where platform constraints allow.
7. Vault and AI/MCP features behind secure, user-configurable network services.
8. Per-platform memory, GPU, suspend/resume and certification validation.

## License and attribution

This is a derivative project area based on Rustudio. Preserve the upstream GPL-3.0-only license and all original copyright notices. This project is not affiliated with or endorsed by Roblox, Microsoft, or Sony.
