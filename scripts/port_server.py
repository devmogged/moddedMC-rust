#!/usr/bin/env python3
"""Check, replay or start a trusted local server produced by port_pack.py."""

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import port_catalog
import port_jar
import port_trial


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def asset_paths(args, members, shared):
    sources = [Path(report["jar"]) for report, _ in members.values()]
    return [*sources, *args.asset_jar, *map(Path, shared.get("asset_dependencies", ()))]


def pin(args, members, shared):
    """Capture local inputs before verification. Preserve the host's asset search order."""
    server, bot = port_trial.binaries(args)
    assets = [digest(p) for p in asset_paths(args, members, shared)]
    if assets[:len(members)] != [report["sha256"] for report, _ in members.values()]:
        raise ValueError("release archives changed during verification")
    return dict(platform=[sys.platform, platform.machine()], server=digest(server), bot=digest(bot),
                assets=assets)


def played(log):
    # scenario.ps1 hashes every package in the actual world on each boot.
    mods = {}
    with log.open(encoding="utf-8", errors="replace") as lines:
        for line in lines:
            if not line.startswith("[mods] SHA256 "):
                continue
            match = re.fullmatch(r"\[mods\] SHA256 ([a-fA-F0-9]{64}) ([a-z][a-z0-9_-]{0,62})\.mmc", line.rstrip())
            if not match:
                raise ValueError("unexpected package in gameplay run")
            checksum, name = match.groups()
            if mods.setdefault(name, checksum.lower()) != checksum.lower():
                raise ValueError(f"{name} changed between boots")
    return mods


def gameplay_packages(play, members, shared, checked=None):
    """The disposable probes and the final player must have seen the same pack."""
    mods = played(play / "scenario.log")
    if mods.keys() != members.keys() | shared["dependencies"].keys():
        raise ValueError("gameplay log differs from the selected native package list")
    for name, expected in shared["dependencies"].items():
        if mods[name] != expected:
            raise ValueError(f"dependency {name} changed before gameplay")
    if checked is not None:
        for name, checksum in mods.items():
            if checked.get(name) != checksum:
                raise ValueError(f"{name} changed between probes and gameplay")
    return mods


def stage(root, directory, play, args, members, shared):
    """Publish only the final gameplay inputs, after all assertions passed without probes."""
    destination = root / "server"
    if destination.exists() or destination.is_symlink():
        raise ValueError(f"{destination} already exists")
    mods = gameplay_packages(play, members, shared, shared.get("played"))
    lock = dict(format=1, runtime=shared["runtime"], mods=mods, gameplay=shared["gameplay_sha256"],
                releases={k: report["sha256"] for k, (report, _) in members.items()})
    assets = asset_paths(args, members, shared)
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        target = Path(tmp) / "server"
        (target / "mods").mkdir(parents=True)
        (target / "assets").mkdir()
        for binary in port_trial.binaries(args):
            shutil.copy(binary, target / binary.name)
        for name in mods:
            base = root / "verified" if name in members else play
            shutil.copyfile(base / "mods" / f"{name}.mmc", target / "mods" / f"{name}.mmc")
        for index, source in enumerate(assets):
            shutil.copyfile(source, target / "assets" / f"{index:04}.jar")
        shutil.copyfile(directory / "gameplay.txt", target / "gameplay.txt")
        if client := shared.get("client"):
            lock["client"] = client["sha256"]
            shutil.copyfile(directory / port_catalog.SCENARIO, target / port_catalog.SCENARIO)
        (target / "verified.json").write_text(json.dumps(lock, indent=2) + "\n", encoding="utf-8")
        # Start on loopback with the normal authentication defaults, independent of the offline test world.
        (target / "pumpkin.toml").write_text(
            '[networking.java]\naddress = "127.0.0.1:25565"\n\n[networking.bedrock]\nenabled = false\n',
            encoding="utf-8")
        check(target)
        target.rename(destination)
    return destination


def check(root):
    """Derive all paths locally. A digest catches drift, it cannot authenticate an untrusted pack."""
    lock = port_jar.decode(port_jar.safe_path(root / "verified.json").read_bytes(), "verified.json")[0]
    if not isinstance(lock, dict) or lock.get("format") != 1 or not isinstance(lock.get("runtime"), dict):
        raise ValueError("expected a local server from port_pack.py")
    runtime = lock["runtime"]
    if runtime.get("platform") != [sys.platform, platform.machine()]:
        raise ValueError("rebuild this server for the current platform")
    server, bot = port_trial.binaries(argparse.Namespace(bin_dir=root))
    for binary, key in ((server, "server"), (bot, "bot")):
        if digest(port_jar.safe_path(binary)) != runtime.get(key):
            raise ValueError(f"{binary.name} differs from the tested binary")
    if digest(port_jar.safe_path(root / "gameplay.txt")) != lock.get("gameplay"):
        raise ValueError("gameplay scenario changed")
    client = port_jar.safe_path(root / port_catalog.SCENARIO)
    if "client" in lock or client.exists():
        if not client.is_file() or digest(client) != lock.get("client"):
            raise ValueError("client scenario changed")
    mods = {}
    for path in (root / "mods").iterdir():
        if path.name == ".cache" and path.is_dir() and not path.is_symlink():
            continue  # The native loader creates this directory on first use.
        if not path.is_file() or path.suffix != ".mmc":
            raise ValueError(f"unexpected entry in mods: {path.name}")
        mods[path.stem] = digest(port_jar.safe_path(path))
    if not mods or mods != lock.get("mods"):
        raise ValueError("mods differ from the tested packages")
    assets = sorted((root / "assets").iterdir())
    if any(p.name != f"{i:04}.jar" or os.pathsep in str(p) for i, p in enumerate(assets)):
        raise ValueError("unexpected asset path")
    if [digest(port_jar.safe_path(p)) for p in assets] != runtime.get("assets"):
        raise ValueError("asset archives differ from the gameplay run")
    return server, assets


def replay(root, assets, port):
    trials = port_trial.ROOT / "cache/port-trials"
    trials.mkdir(parents=True, exist_ok=True)
    trial = Path(tempfile.mkdtemp(prefix="replay-", dir=trials))
    mods = trial / "mods"
    mods.mkdir()
    for path in (root / "mods").glob("*.mmc"):
        shutil.copyfile(path, mods / path.name)
    args = argparse.Namespace(bin_dir=root, port_number=port)
    port_trial.build_and_run(trial, [], root / "gameplay.txt", args, assets)
    print(f"Gameplay replay passed. See {trial / 'scenario.log'}")


def client_command(harness, scenario, server, bot, mods, port, trial):
    if not 1 <= port < 65535:
        raise ValueError("choose a client test port with an adjacent resource pack port")
    return [harness.resolve(strict=True), "client", scenario, "--subject", server, "--subject-mods", mods,
            "--bot", bot, "--client-launcher", port_trial.ROOT / "scripts/client.ps1", "--port", str(port),
            "--run-root", trial, "--json"]


def client_batch_command(harness, scenarios, server, bot, mods, port, trial, *, warm_diagnostic=False):
    if not scenarios:
        raise ValueError("client_batch_command requires at least one scenario")
    if not 1024 <= port <= 65535 - len(scenarios) * 2 + 1:
        raise ValueError("choose a client batch base port with disjoint server/resource-pack ports")
    command = [harness.resolve(strict=True), "client-batch", *scenarios, "--subject", server, "--subject-mods", mods,
               "--bot", bot, "--client-launcher", port_trial.ROOT / "scripts/client.ps1", "--port", str(port),
               "--run-root", trial, "--json"]
    if warm_diagnostic:
        command.append("--warm-diagnostic")
    return command


def run_client(root, assets, harness, port):
    scenario = root / port_catalog.SCENARIO
    if not scenario.is_file():
        raise ValueError("no client fixture staged, generate a pack with --catalog and no external catalogs")
    server, bot = port_trial.binaries(argparse.Namespace(bin_dir=root))
    trials = port_trial.ROOT / "cache/port-trials"
    trials.mkdir(parents=True, exist_ok=True)
    trial = Path(tempfile.mkdtemp(prefix="client-", dir=trials))
    cmd = client_command(harness, scenario, server, bot, root / "mods", port, trial)
    env = dict(os.environ, MODDEDMC_ASSET_JARS=os.pathsep.join(map(str, assets)))
    log = trial / "result.json"
    print(f"Client evidence: {log}", flush=True)
    with log.open("wb") as output:
        result = subprocess.run(cmd, env=env, cwd=port_trial.ROOT, stdout=output)
    if result.returncode or json.loads(log.read_bytes()).get("status") != "PASS":
        raise RuntimeError(f"client check did not pass, see {log}")
    print("Client checks passed.")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="trusted server folder from --local-server")
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--run", action="store_true", help="start the server in its own directory")
    action.add_argument("--replay", action="store_true", help="repeat the player checks in a fresh world")
    action.add_argument("--client", type=Path, metavar="HARNESS", help="run the staged fixture with moddedmc-harness")
    parser.add_argument("--port-number", type=int, help="disposable test port")
    args = parser.parse_args(argv)
    if args.port_number is not None and not (args.replay or args.client):
        parser.error("--port-number applies only to --replay and --client")
    try:
        root = args.directory.resolve(strict=True)
        server, assets = check(root)
        port = 25565 if args.port_number is None else args.port_number
        if args.client:
            run_client(root, assets, args.client, port)
        elif args.replay:
            replay(root, assets, port)
        elif args.run:
            env = dict(os.environ, MODDEDMC_ASSET_JARS=os.pathsep.join(map(str, assets)))
            return subprocess.run([server], cwd=root, env=env).returncode
        else:
            print("Local inputs match. Use --replay for a fresh test or --run to play.")
    except (OSError, RuntimeError, ValueError) as error:
        parser.error(str(error))
    return 0


if __name__ == "__main__":
    sys.exit(main())
