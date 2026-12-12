<h1 align="center"><a href="https://devmogged.github.io/moddedMC-rust/"><img src="site/assets/banner.png" width="100%" alt="moddedMC-rust"></a></h1>

**Host modded Minecraft Java 26.3 on a Rust server.** The host chooses the mods. Players install one Fabric companion that gets models, sounds, screens and controls from each server.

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
3. Start the server and check the console for loaded mods. Use **This PC** to join locally, **LAN** for your network, or share your configured tunnel address.

[Back up your world before removing mods](docs/MOD-ABI.md#for-server-owners). The app installs `.mmc` files. The separate [Fabric converter](recompiler/README.md) handles a limited subset of JARs.

## Performance

On the same Windows PC, **moddedMC started in 97 ms versus 10.05 s for vanilla Java 26.3**. Those are [median fresh starts over five runs](docs/perf/BASELINE.md#unmodified-reference-binaries) with no mods. With 32 mod archives, a [separate memory optimization](docs/perf/BASELINE.md#process-startup) cut median peak memory during startup from **901 MB to 635 MB**.

[![Latest paired CI benchmark comparing the base and candidate builds](https://devmogged.github.io/moddedMC-rust/perf-latest.svg)](https://devmogged.github.io/moddedMC-rust/#performance)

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
