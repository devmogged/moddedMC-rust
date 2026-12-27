<h1 align="center"><a href="https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4"><img src="site/assets/windfall.jpg" width="100%" alt="moddedMC-rust — watch the Windfall setup walkthrough (1 min 36 sec)"></a></h1>

**Host modded Minecraft Java 26.4.1 on a Rust server.** The host chooses the mods. Players install one Fabric companion that gets models, sounds, screens and controls from each server.

[**Watch the Windfall walkthrough (1:36)**](https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4) · [Create a server](https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4#t=6.4) · [Share via playit.gg](https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4#t=25.6) · [Invite via Tailscale](https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4#t=32.8) · [Join with Fabric](https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4#t=43.2)

Windfall previews a work in progress. It uses example addresses and shows how to install Create, invite friends and use a mechanical press.

[Check mod progress and known gaps](https://devmogged.github.io/moddedMC-rust/#progress) · [Performance](#performance) · [Build from source](#build-from-source) · [Contribute](CONTRIBUTING.md)

<a id="play"></a>

## Join a server

1. Install [Fabric Loader](https://fabricmc.net/use/installer/) 0.20.1 or newer for Minecraft 26.4.1 with Java 25 or newer.
2. Put the companion JAR from the [matching release](https://github.com/devmogged/moddedMC-rust/releases) in that profile’s `mods/` folder. If the release has no companion, get the matching build from your host or [build it](docs/COMPANION.md#build-developers).
3. Launch Fabric, open **Multiplayer** and enter the server address. Leave individual mods on the server.

A vanilla client can join only if the server has no mods loaded.

<a id="host-a-server"></a>

## Host on Windows

1. Run the x64 setup executable from [Releases](https://github.com/devmogged/moddedMC-rust/releases) if there is a current matching release. The app downloads the server on first launch. The published installer may predate the capabilities described here; for current source behavior, use a [matched source build](#build-from-source) and its [Companion](docs/COMPANION.md#build-developers).
2. Choose **New server**. With the server stopped, open **Mods → Add mod** and select a Windows x86-64 `.mmc` file. Mods run native code, so install only mods you trust.
3. Start the server and check the console for loaded mods. Use **This PC** to join locally or **LAN** for friends on your network.
4. For friends outside your network, choose **Get a playit address**. Share that address and the Companion JAR matching your running server. In current compatible builds, the player accepts the required resource pack and receives the mod assets over the same game connection, using one Playit tunnel and no extra networking software on their PC. A configured public pack URL in automatic mode, older clients without this capability or packs outside the [transport limits](docs/COMPANION.md#resource-packs-through-a-single-game-tunnel) still need reachable HTTP.

[Back up your world before removing mods](docs/MOD-ABI.md#for-server-owners). The app installs `.mmc` files. The released server does not bundle the separate [Fabric converter](recompiler/README.md): converting a new supported Java JAR requires a source checkout and its toolchain on the server.

## Performance

The [performance table](https://devmogged.github.io/moddedMC-rust/#performance) compares **vanilla Java 26.4.1**, **the latest measured main** and **main before the last ten merged PRs labelled `perf`**. The last column shows how much each metric changed over those ten merges. Each comparison uses one machine, one bot build and the same workload.

[![Java, latest measured main and main ten performance merges ago, with the change in each metric](https://devmogged.github.io/moddedMC-rust/perf-latest.svg)](https://devmogged.github.io/moddedMC-rust/#performance)

With ten explorers and no mods, all three servers held 20 TPS on the [December 15 Windows run](docs/perf/BASELINE.md#three-way-comparison). Mean ticks took **29.65 ms on Java, 24.43 ms on main and 24.37 ms ten performance merges earlier**. Main used 455 MiB of steady memory, but had the highest 99th-percentile tick time at 62.79 ms.

Select a workload for memory, CPU, traffic and tick percentiles. Choose **Create**, **Full pack** or **Individual mods** for moddedMC results. Java always runs without mods. [Test method and earlier measurements](docs/perf/BASELINE.md#recent-measurements-on-pages) · [Known performance issues](docs/perf/STATUS.md)

## Build from source

On Windows, install Git, Rust via [rustup](https://rustup.rs/) and the MSVC C++ build tools. From the repository root in PowerShell, point the build at your Minecraft 26.4.1 server JAR and run the Counter smoke test.

```powershell
git submodule update --init
$env:PUMPKIN_MINECRAFT_SERVER_JAR = "C:\path\to\26.4.1\server.jar"
.\scripts\engine.ps1 build
.\scripts\pack-mod.ps1 -Crate counter
.\scripts\scenario.ps1 -Scenario tests\scenarios\m1-counter.txt -RunDir run\m1 -Fresh
```

The default outputs are `engine\target\pack\pack-dev.exe` and `target\mods\counter.mmc`. For deployment use `.\scripts\engine.ps1 build -Profile release`. See [command-line hosting and desktop development](docs/DEVICES.md#run-from-source) or the [mod API](docs/MOD-ABI.md#interface-index).

Built on [Pumpkin](https://pumpkinmc.org/) through [mmc-engine](https://github.com/devmogged/mmc-engine). Thanks to the original mod authors. This independent project has no affiliation with Mojang Studios, Microsoft or Pumpkin. Minecraft is a trademark of Mojang Studios.
