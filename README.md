# moddedMC-rust

Modded Minecraft Java 26.3 on a fast, light Rust server. Popular Forge and Fabric mods are ported to Rust and run entirely on the server, which aims to play exactly like the original mods while starting in under a second and using a fraction of the RAM.

The server is [mmc-engine](https://github.com/devmogged/mmc-engine), our fork of [Pumpkin](https://github.com/Pumpkin-MC/Pumpkin). Players join with a Fabric 26.3 client and the one [moddedMC companion](docs/COMPANION.md) mod, which gets every server mod's items, models, sounds, screens and keybinds from the server, so nobody installs the mods themselves.

## Progress

[![How much of each original mod its port has](https://devmogged.github.io/moddedMC-rust/progress.svg)](https://devmogged.github.io/moddedMC-rust/)

Each bar is the share of the original mod's blocks, items and mobs that the Rust port registers. Add-ons that only add recipes are counted by recipe. Colour is the port's status in [docs/BACKLOG.md](docs/BACKLOG.md), which also lists what each port still lacks. A full bar means all the content is there, not that every mechanic matches yet; a port is only marked done once it plays like the original.

The chart redraws itself on every push to `main` and every hour, from the code on `main` and `docs/BACKLOG.md`. Click it for the full [progress site](https://devmogged.github.io/moddedMC-rust/). To draw it locally, run `python scripts/port-progress.py`.

## How it works

Each mod is a native library packaged as a `.mmc` file. Server owners drop it into `mods/` and restart. Mods talk to the server through a small, stable C ABI, so a mod built once keeps working across server updates. Large ports such as Create and Saints Dragons ask for named, versioned interfaces for the engine operations they need, and keep their own mechanics.

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): how the server, host and mods fit together.
- [docs/MOD-ABI.md](docs/MOD-ABI.md): the ABI, for server owners and mod authors. Its [interface index](docs/MOD-ABI.md#interface-index) lists every engine interface a mod can use and the calls in each.
- [docs/PORTS.md](docs/PORTS.md): how to port a mod.
- [docs/ROADMAP.md](docs/ROADMAP.md): where the project is going.

## Play

Install [Fabric](https://fabricmc.net/) for Minecraft 26.3 and put [moddedmc-companion.jar](https://github.com/devmogged/moddedMC-rust/releases/latest/download/moddedmc-companion.jar) in its `mods/` folder. Then join a moddedMC server like any other.

## Host a server

```powershell
cargo build -p moddedmc --release
target\release\moddedmc.exe run --dir myserver --server engine\target\pack\pack-dev.exe --tunnel playit
# [moddedmc] players join <name>.tun.ply.gg (or <ip>:<port>)
```

Mods go in `myserver\mods`. `--tunnel playit` uses a linked playit agent (run `playit` once to link it); `--tunnel tailscale` prints this machine's tailnet address. A new server folder has telemetry off.

The desktop app in `app/` manages devices, servers, mods and backups, and each hosting machine runs `agent/` ([docs/DEVICES.md](docs/DEVICES.md)):

```powershell
cargo build -p moddedmc-agent --release
target\release\moddedmc-agent.exe
cd app; npm install; npm run tauri dev   # npm run dev previews the UI in a browser with sample data
```

## Build from source

```powershell
git submodule update --init
# The engine build reads vanilla data from Mojang's 26.3 server jar.
$env:PUMPKIN_MINECRAFT_SERVER_JAR = "<path to the 26.3 server.jar>"
scripts\engine.ps1 build                    # engine\target\pack\pack-dev.exe + test bot (first build ~12 min, then seconds)
scripts\pack-mod.ps1 -Crate counter         # build a mod -> target\mods\counter.mmc
scripts\scenario.ps1 -Scenario tests\scenarios\m1-counter.txt -RunDir run\m1 -Fresh
```

## Contributing

Bug reports, bug fixes and new ports are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first: features and changes to the mod ABI or the engine start as an issue. Engine changes go to [devmogged/mmc-engine](https://github.com/devmogged/mmc-engine).

## Acknowledgements

- [Pumpkin](https://pumpkinmc.org/), the Rust Minecraft server mmc-engine is built on.
- The authors of every mod we port. Each port's crate description names the original release it follows.

This is an independent community project, not affiliated with or endorsed by Mojang Studios, Microsoft, or the Pumpkin project. Minecraft is a trademark of Mojang Studios.
