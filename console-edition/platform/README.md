# Platform adapters

This directory is reserved for native platform shims.

- `xbox/`: Xbox GDK / GDKX integration. Do not add guessed headers, APIs, or binaries. Implement only with licensed SDK documentation and a registered development environment.
- `playstation/`: PlayStation SDK integration. Implement only after PlayStation Partners approval and authorized SDK access.

Both adapters must translate native controller input into `larpstudio_console_input::ControllerState`. They must not leak vendor-specific button enums into the shared UI.

Required platform services: controller polling, graphics surface/device creation, secure storage, file picker / project storage, user identity, suspend/resume, network lifecycle, crash reporting, package metadata and certification hooks.
