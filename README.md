<h1 align="center"><a href="https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4"><img src="site/assets/windfall.jpg" width="100%" alt="moddedMC-rust — watch the Windfall setup walkthrough (1 min 36 sec)"></a></h1>

**Host modded Minecraft Java 26.3 on a Rust server.** The host chooses the mods. Players install one Fabric companion that gets models, sounds, screens and controls from each server.

[**Watch the Windfall walkthrough (1:36)**](https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4) · [Create a server](https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4#t=6.4) · [Share via playit.gg](https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4#t=25.6) · [Invite via Tailscale](https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4#t=32.8) · [Join with Fabric](https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4#t=43.2)

Windfall previews a work in progress. It uses example addresses and shows how to install Create, invite friends and use a mechanical press.

[Check mod progress and known gaps](https://devmogged.github.io/moddedMC-rust/#progress) · [Performance](#performance) · [Build from source](#build-from-source) · [Contribute](CONTRIBUTING.md)

<a id="play"></a>

## Join a server

1. Install [Fabric Loader](https://fabricmc.net/use/installer/) 0.20.1 or newer for Minecraft 26.3 with Java 25 or newer.
2. Put the companion JAR from the [matching release](https://github.com/devmogged/moddedMC-rust/releases) in that profile’s `mods/` folder. If the release has no companion, get the matching build from your host or [build it](docs/COMPANION.md#build-developers).
3. Launch Fabric, open **Multiplayer** and enter the server address. Leave individual mods on the server.

A vanilla client can join only if the server has no mods loaded.

<a id="host-a-server"></a>

## Host on Windows

1. Run the x64 setup executable from [Releases](https://github.com/devmogged/moddedMC-rust/releases/latest). The app downloads the server on first launch.
2. Choose **New server**. With the server stopped, open **Mods → Add mod** and select a Windows x86-64 `.mmc` file. Mods run native code, so install only mods you trust.
3. Start the server and check the console for loaded mods. Use **This PC** to join locally or **LAN** for friends on your network.
4. For remote players, use **Get a playit address** and approve the connection in your browser, or [share the host machine via Tailscale](https://tailscale.com/docs/features/sharing). For Tailscale, wait for your friend to accept the invitation. Send the address with its port and a link to the matching companion JAR.

[Back up your world before removing mods](docs/MOD-ABI.md#for-server-owners). The app installs `.mmc` files. The separate [Fabric converter](recompiler/README.md) handles a limited subset of JARs.

## Performance

On the same Windows PC, **moddedMC started in 97 ms versus 10.05 s for vanilla Java 26.3**. Those are [median fresh starts over five runs](docs/perf/BASELINE.md#unmodified-reference-binaries) with no mods. With 32 mod archives, a [separate memory optimization](docs/perf/BASELINE.md#process-startup) cut median peak memory during startup from **901 MB to 635 MB**.

[![Latest paired CI benchmark comparing the base and candidate builds](https://devmogged.github.io/moddedMC-rust/perf-latest.svg)](https://devmogged.github.io/moddedMC-rust/#performance)

With all 33 ported mods, a restart reached ready in 2.4 s on 2026-12-15, down from 14.3 s that morning. The [full sweep](docs/perf/STATUS.md#2026-12-15-full-sweep) has every scenario, each mod alone and the open regressions.

[CI drops 10,000 items and 1,000 XP orbs](tests/bench/ci-perf-gate.txt) to compare two server builds. [Explore runs and hardware](https://devmogged.github.io/moddedMC-rust/#performance) or see [modded exploration and factory results](docs/perf/BASELINE.md#post-join-network-and-ram-32-buja-archives-companion-flags-4095).

## Build from source

On Windows, install Git, Rust via [rustup](https://rustup.rs/) and the MSVC C++ build tools. From the repository root in PowerShell, point the build at your Minecraft 26.3 server JAR and run the Counter smoke test.

```powershell
git submodule update --init
$env:PUMPKIN_MINECRAFT_SERVER_JAR = "C:\path\to\26.3\server.jar"
.\scripts\engine.ps1 build
.\scripts\pack-mod.ps1 -Crate counter
.\scripts\scenario.ps1 -Scenario tests\scenarios\m1-counter.txt -RunDir run\m1 -Fresh
```

The default outputs are `engine\target\pack\pack-dev.exe` and `target\mods\counter.mmc`. For deployment use `.\scripts\engine.ps1 build -Profile release`. See [command-line hosting and desktop development](docs/DEVICES.md#run-from-source) or the [mod API](docs/MOD-ABI.md#interface-index).

Built on [Pumpkin](https://pumpkinmc.org/) through [mmc-engine](https://github.com/devmogged/mmc-engine). Thanks to the original mod authors. This independent project has no affiliation with Mojang Studios, Microsoft or Pumpkin. Minecraft is a trademark of Mojang Studios.
