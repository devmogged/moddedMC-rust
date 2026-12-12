# moddedMC desktop app

The app helps hosts run Minecraft servers on their own machines and helps friends join. Only the owner gets administrative controls.

## Platform

[app/](app/) is a separate Tauri 2 workspace with a Rust backend and a React, TypeScript and Vite frontend. The [device agent](docs/DEVICES.md) provides the same controls locally, over SSH and through the owner’s Tailscale account.

## Host workflow

1. Add a device or discover an existing server. Show connectivity, CPU, memory and disk space. Support agent installation over SSH.
2. Browse public and private `.mmc` ports. Build packs on the host’s faster machine for Windows x86-64 or Linux ARM64 and deploy to the target device. A Raspberry Pi should never need to compile a pack.
3. Manage startup, shutdown, restart, console commands, backups and pregeneration. Show tick time, TPS, memory, CPU, player count and crashes. Keep the app responsive during long builds.
4. Explain destructive changes and snapshot the stopped server first. If the snapshot fails, stop the change. Changing a running world’s mod set requires a restart.
5. Share a join address without sharing administrative access.

## Player workflow

The [current setup](README.md#join-a-server) uses a Fabric profile with one companion. The goal for friend mode is to install the matching profile and add the server automatically, with a ZIP fallback. Cache assets across joins for slow connections. Support offline servers and default, public API or player-selected skins.

## Design

Follow the [design system](DESIGN.md). Use a dense dark layout with one warm accent, make health easy to scan and respect reduced motion. Avoid explanatory clutter, official logos and any implication of endorsement.

The final product name, icon and whether friend mode ships separately remain open.
