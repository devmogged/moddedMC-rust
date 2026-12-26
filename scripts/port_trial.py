"""Exercise generated modules in an isolated Cargo workspace with the real server and bot."""

import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
from pathlib import Path

from port_jar import safe_path, write_files
from port_native import crate, evidence, outputs, release_pairs, scenario

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_SEED = 12345
MAX_MODEL_SELECTION = 24_000
# Cargo releases its target lock before a .mmc reads the resulting library.
_PACKAGE_BUILD_LOCK = threading.Lock()


def workspace(directory, *, members=None):
    """Use the same SDK and lockfile without editing the checkout's workspace or ports."""
    api = json.dumps((ROOT / "api").as_posix(), ensure_ascii=False)
    crates = ["crates/*"] if members is None else [f"crates/{name}" for name in members]
    (directory / "Cargo.toml").write_text(f'''[workspace]
resolver = "3"
members = {json.dumps(crates)}

[workspace.package]
edition = "2024"
license = "MIT OR Apache-2.0"

[workspace.dependencies]
moddedmc-api = {{ path = {api} }}

[profile.pack]
inherits = "release"
lto = false
codegen-units = 256
incremental = true

[profile.dev-pack]
inherits = "dev"
opt-level = 1
debug = false
codegen-units = 256
incremental = true
''', encoding="utf-8")
    shutil.copyfile(ROOT / "Cargo.lock", directory / "Cargo.lock")


def generate(entries, directory, blocks=False):
    packages, all_items, reports = [], {}, []
    seen = set()
    kind = "blocks" if blocks else "items"
    for entry, release, declarations, updates in release_pairs(entries, [kind]):
        name = "trial-" + Path(entry["port"]).name
        if name in seen:
            raise ValueError(f"duplicate trial package {name}")
        seen.add(name)
        items, skipped = declarations[kind]
        if conflict := all_items.keys() & items.keys():
            raise ValueError(f"multiple releases declare {min(conflict)}")
        report = dict(entry, **evidence(release, items, skipped, blocks))
        report.update(updates.get(kind, {}))
        reports.append(report)
        if not items:
            continue
        port = directory / "crates" / name
        files = crate(port, f"Isolated release trial {release.sha256}", blocks)
        files.update(outputs(port, release, items, blocks))
        write_files(files)
        packages.append(name)
        all_items.update(items)
    return packages, all_items, reports


def _translate_fast_cmd(script, params, env):
    """Translate pack-mod.ps1 / scenario.ps1 calls to native Python runners."""
    if env.get("MMC_PORT_USE_PWSH") == "1":
        return None
    str_params = [str(p) for p in params]
    if script == "pack-mod.ps1":
        pack_py = ROOT / "scripts" / "pack_mod.py"
        if not pack_py.is_file():
            return None
        out = [sys.executable, str(pack_py)]
        i = 0
        has_profile = False
        while i < len(str_params):
            low = str_params[i].lower()
            if low == "-crate" and i + 1 < len(str_params):
                out.extend(["--crate", str_params[i + 1]]); i += 2
            elif low == "-outdir" and i + 1 < len(str_params):
                out.extend(["--out-dir", str_params[i + 1]]); i += 2
            elif low == "-manifestpath" and i + 1 < len(str_params):
                out.extend(["--manifest-path", str_params[i + 1]]); i += 2
            elif low == "-dependencies" and i + 1 < len(str_params):
                out.extend(["--dependencies", str_params[i + 1]]); i += 2
            elif low == "-features" and i + 1 < len(str_params):
                out.extend(["--features", str_params[i + 1]]); i += 2
            elif low == "-profile" and i + 1 < len(str_params):
                out.extend(["--profile", str_params[i + 1]]); has_profile = True; i += 2
            elif low == "-release":
                out.append("--release"); has_profile = True; i += 1
            elif low == "-nobuild":
                out.append("--no-build"); i += 1
            else:
                return None
        if not has_profile and env.get("MMC_PORT_CARGO_PROFILE"):
            out.extend(["--profile", env["MMC_PORT_CARGO_PROFILE"]])
        return out
    if script == "scenario.ps1":
        fast_py = ROOT / "scripts" / "fast_scenario.py"
        if not fast_py.is_file():
            return None
        out = [sys.executable, str(fast_py)]
        scenario_file = None
        selected_dir = None
        run_dir = None
        no_cache = env.get("MMC_SCENARIO_CACHE") == "off"
        i = 0
        while i < len(str_params):
            low = str_params[i].lower()
            if low == "-scenario" and i + 1 < len(str_params):
                scenario_file = str_params[i + 1]; i += 2
            elif low == "-exe" and i + 1 < len(str_params):
                out.extend(["--exe", str_params[i + 1]]); i += 2
            elif low == "-botexe" and i + 1 < len(str_params):
                out.extend(["--bot-exe", str_params[i + 1]]); i += 2
            elif low == "-modsdirectory" and i + 1 < len(str_params):
                selected_dir = Path(str_params[i + 1])
                out.extend(["--mods-dir", str_params[i + 1]]); i += 2
            elif low == "-port" and i + 1 < len(str_params):
                out.extend(["--port", str_params[i + 1]]); i += 2
            elif low == "-rundir" and i + 1 < len(str_params):
                run_dir = Path(str_params[i + 1])
                out.extend(["--run-dir", str_params[i + 1]]); i += 2
            elif low in ("-seed", "-defaultseed") and i + 1 < len(str_params):
                out.extend(["--seed" if low == "-seed" else "--default-seed", str_params[i + 1]]); i += 2
            elif low in ("-simulationdistance", "-defaultsimulationdistance") and i + 1 < len(str_params):
                out.extend(["--simulation-distance" if low == "-simulationdistance" else "--default-simulation-distance",
                            str_params[i + 1]]); i += 2
            elif low == "-viewdistance" and i + 1 < len(str_params):
                out.extend(["--view-distance", str_params[i + 1]]); i += 2
            elif low == "-maxplayers" and i + 1 < len(str_params):
                out.extend(["--max-players", str_params[i + 1]]); i += 2
            elif low == "-requiredmmccount" and i + 1 < len(str_params):
                out.extend(["--required-mmc-count", str_params[i + 1]]); i += 2
            elif low == "-compression":
                out.append("--compression"); i += 1
            elif low == "-keep":
                out.append("--keep-run-dir"); i += 1
            elif low == "-failfast":
                out.append("--fail-fast"); i += 1
            elif low == "-nocache":
                no_cache = True; i += 1
            else:
                return None
        if not scenario_file or not no_cache:
            return None  # Preserve the ordinary runner's content-keyed cache when eligible.
        # Do not silently execute unsupported fixture semantics through the fast path.
        from fast_scenario import explicit_asset_mode, no_symlink_path, read_strict_scenario, selected_packages
        if not explicit_asset_mode(env):
            return None  # The ordinary runner alone owns implicit main-cache JAR discovery.
        path = Path(scenario_file)
        path = path if path.is_absolute() else ROOT / path
        if selected_dir is not None and not selected_dir.is_absolute():
            selected_dir = ROOT / selected_dir
        try:
            if run_dir is not None:
                run_dir = no_symlink_path(run_dir if run_dir.is_absolute() else ROOT / run_dir)
                if run_dir.exists() and (not run_dir.is_dir() or any(run_dir.iterdir())):
                    return None
            lines, _ = read_strict_scenario(path)
            selected_packages(lines, selected_dir)
        except (OSError, ValueError):
            return None
        out.extend(["--strict-proof", "--no-cache", scenario_file])
        return out
    return None


def run_script(shell, script, params, log, env):
    fast_cmd = _translate_fast_cmd(script, params, env)
    cmd = fast_cmd if fast_cmd is not None else [shell, "-NoProfile", "-File", ROOT / "scripts" / script, *params]
    with log.open("wb") as output:
        result = subprocess.run(cmd, cwd=ROOT, env=env, stdout=output, stderr=subprocess.STDOUT)
    if result.returncode:
        with log.open(encoding="utf-8", errors="replace") as output:
            first = next((line.strip() for line in output if "FAIL:" in line or "error:" in line
                          or line.startswith("error[E")), "")
        raise RuntimeError(f"{script} exited with {result.returncode}. {first[:240]} See {log}")


_DEFAULT_RUN_SCRIPT = run_script


def new_workspace(prefix):
    parent = ROOT / "cache/port-trials"
    parent.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix=prefix, dir=parent))
    workspace(directory)
    return directory


def binaries(args):
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "engine/target")).resolve()
    folder = (args.bin_dir or target / "pack").resolve()
    server, bot = (folder / (name + (".exe" if os.name == "nt" else "")) for name in ("pack-dev", "moddedmc-bot"))
    for binary in (server, bot):
        if not binary.is_file():
            raise ValueError(f"missing {binary}, use --bin-dir or build the server and bot first")
    return server, bot


def workspace_ports(names):
    """Resolve Cargo names from checked-out mods/* members, never a manifest's supplied path."""
    wanted = set(names)
    ports = {}
    for manifest in (ROOT / "mods").glob("*/Cargo.toml"):
        with safe_path(manifest).open("rb") as source:
            package = tomllib.load(source).get("package")
        name = package.get("name") if isinstance(package, dict) else None
        if not isinstance(name, str) or name not in wanted:
            continue
        if name in ports:
            raise ValueError(f"ambiguous workspace package {name}")
        ports[name] = manifest.parent
    missing = wanted - ports.keys()
    if missing:
        raise ValueError("missing workspace package " + ", ".join(sorted(missing)))
    return ports


def build_workspace_mods(directory, names):
    """Build each selected workspace crate once into a new trial, using normal pack defaults."""
    shell = shutil.which("pwsh") or shutil.which("powershell")
    use_pwsh = os.environ.get("MMC_PORT_USE_PWSH") == "1"
    if not shell and (use_pwsh or run_script is not _DEFAULT_RUN_SCRIPT):
        raise ValueError("building native packages requires PowerShell")
    mods = directory / "mods"
    mods.mkdir()
    ports = sorted(workspace_ports(names).items())
    with _PACKAGE_BUILD_LOCK:
        prebuilt = False
        profile = os.environ.get("MMC_PORT_CARGO_PROFILE", "pack")
        if len(ports) > 1 and not use_pwsh and run_script is _DEFAULT_RUN_SCRIPT:
            batch_cmd = ["cargo", "build", "--profile", profile]
            for name, _ in ports:
                batch_cmd.extend(["-p", name])
            batch_log = directory / "_batch_cargo_build.log"
            from pack_mod import _fast_linker_env, guard_shared_sdk_cache

            env = os.environ.copy()
            effective_env = _fast_linker_env(env) if profile == "pack" and env.get("CARGO_TARGET_DIR") else env
            receipt = guard_shared_sdk_cache(ROOT, profile, effective_env)
            if receipt is not None:
                env = effective_env
            with batch_log.open("wb") as out:
                if receipt is not None:
                    out.write((json.dumps(receipt, sort_keys=True) + "\n").encode())
                    out.flush()
                res = subprocess.run(batch_cmd, cwd=ROOT, env=env, stdout=out, stderr=subprocess.STDOUT)
            prebuilt = res.returncode == 0
        failures = {}
        for name, port in ports:
            try:
                params = ["-Crate", name, "-OutDir", mods]
                if port.name != name:
                    params.extend(["-ManifestPath", port / "Cargo.toml"])
                if prebuilt:
                    params.extend(["-Profile", profile, "-NoBuild"])
                run_script(shell or "pwsh", "pack-mod.ps1", params, directory / f"{name}.log", os.environ.copy())
            except RuntimeError as error:
                failures[name] = str(error)
    return failures


MAX_CACHE_SCAN_ENTRIES = 16_384


def pinned_asset_cache_preflight(world, jars):
    """Match the host's ancestor cache search conservatively without reading archive bytes."""
    if not jars:
        raise ValueError("pinned asset preflight requires explicit local JARs")
    pinned = {Path(jar) for jar in jars}
    if len(pinned) != len(jars):
        raise ValueError("duplicate pinned asset JAR paths")
    checked = matches = entries = 0
    for parent in (world, *world.parents):
        cache = parent / "cache"
        try:
            mode = cache.lstat().st_mode
        except FileNotFoundError:
            continue
        except OSError:
            raise ValueError("cannot inspect an ancestor asset cache") from None
        if not stat.S_ISDIR(mode):
            raise ValueError("ancestor asset cache is linked or not a directory")
        checked += 1
        try:
            with os.scandir(cache) as found:
                for candidate in found:
                    entries += 1
                    if entries > MAX_CACHE_SCAN_ENTRIES:
                        raise ValueError("ancestor asset cache scan exceeds entry limit")
                    if not candidate.name.lower().endswith(".jar"):
                        continue
                    # A release can claim a different namespace than its filename.
                    # Do not guess whether an unknown cache candidate is irrelevant.
                    if (Path(candidate.path) not in pinned
                            or not candidate.is_file(follow_symlinks=False)):
                        raise ValueError("ancestor asset cache contains an unpinned or linked JAR candidate")
                    matches += 1
        except OSError:
            raise ValueError("cannot inspect an ancestor asset cache") from None
    return {"status": "no unpinned ambient JARs observed", "caches": checked, "pinned_candidates": matches}


def build_and_run(directory, packages, recipe, args, assets, dependencies=(), verify=None, *, manifests=None,
                  capture=None, reuse=False, fail_fast=False, packaged_art=False, model_states=(),
                  packaged_assets_only=False, pinned_asset_preflight=None):
    if not 1 <= args.port_number <= 65535:
        raise ValueError("invalid trial port")
    if pinned_asset_preflight is not None and (not capture or packaged_assets_only or packaged_art):
        raise ValueError("pinned asset preflight requires a captured release-asset trial")
    if packaged_assets_only and assets:
        raise ValueError("packaged-only checks cannot supply release asset JARs")
    shell = shutil.which("pwsh") or shutil.which("powershell")
    if not shell:
        raise ValueError("the server scenario requires PowerShell")
    server, bot = binaries(args)
    assets = [str(Path(path).resolve(strict=True)) for path in assets]
    if any(os.pathsep in path for path in assets):
        raise ValueError("asset JAR paths cannot contain a search-path separator")
    env = os.environ.copy()
    if pinned_asset_preflight is not None and env.get("MODDEDMC_PACKAGED_ASSETS_ONLY") == "1":
        raise ValueError("ambient packaged-only mode disables pinned release JARs")
    env.setdefault("CARGO_TARGET_DIR", str(ROOT / "target"))
    mods = directory / "mods"
    with _PACKAGE_BUILD_LOCK:
        for name in packages:
            manifest = (manifests or {}).get(name, directory / "crates" / name / "Cargo.toml")
            params = ["-Crate", name, "-ManifestPath", manifest, "-OutDir", mods]
            if dependencies:
                params += ["-Dependencies", ",".join(dependencies)]
            run_script(shell, "pack-mod.ps1", params, directory / f"{name}.log", env)
            if verify:
                verify(mods / f"{name}.mmc")
    built = time.monotonic()
    # The original releases are local asset sources, never placed in the server's mods directory.
    env["MODDEDMC_ASSET_JARS"] = os.pathsep.join(assets)
    if packaged_assets_only:
        env["MODDEDMC_PACKAGED_ASSETS_ONLY"] = "1"
        # Empty search entries: keep scenario.ps1 from replacing an empty variable
        # with main-checkout JARs. The host separately skips all JAR discovery.
        env["MODDEDMC_ASSET_JARS"] = os.pathsep
    if packaged_art:
        env["MODDEDMC_HARNESS_MODEL_REPORT"] = "1"
        env["MODDEDMC_PACKAGED_ASSETS_ONLY"] = "1"
        keys = ",".join(sorted(model_states))
        if len(keys) > MAX_MODEL_SELECTION:
            raise ValueError("too many block models for one report, narrow --select")
        env["MODDEDMC_HARNESS_MODEL_STATES"] = keys
    run = ROOT / "run" / directory.name
    if run.exists():
        raise ValueError(f"trial directory already exists: {run}")
    params = ["-Scenario", recipe, "-Exe", server, "-BotExe", bot, "-ModsDirectory", mods,
              "-Port", str(args.port_number), "-Compression", "-DefaultSeed", str(getattr(args, "worldgen_seed", DEFAULT_SEED)),
              "-DefaultSimulationDistance", "4"]
    if not reuse or capture:
        params.append("-NoCache")
    if fail_fast:
        params.append("-FailFast")
    log = directory / "scenario.log"
    if capture:
        # Retain the server pack just long enough to read its actual model allocations.
        run.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="catalog-", dir=run.parent) as tmp:
            if pinned_asset_preflight is not None:
                pinned_asset_preflight(pinned_asset_cache_preflight(Path(tmp), assets))
            try:
                run_script(shell, "scenario.ps1", [*params, "-RunDir", Path(tmp).relative_to(ROOT), "-Keep"], log, env)
            except RuntimeError:
                # Keep the raw startup evidence even when an assertion stopped the run before capture.
                raw = Path(tmp) / "scenario.log"
                if raw.is_file():
                    shutil.copyfile(safe_path(raw), directory / "server.log")
                raise
            capture(Path(tmp))
    else:
        run_script(shell, "scenario.ps1", [*params, "-RunDir", run.relative_to(ROOT)], log, env)
    return built


def trial(entries, args):
    start = time.monotonic()
    directory = new_workspace("native-")
    kind = "blocks" if args.blocks else "items"
    packages, items, reports = generate(entries, directory, args.blocks)
    (directory / "declarations.json").write_text(json.dumps(reports, sort_keys=True, indent=2), encoding="utf-8")
    if not packages:
        raise ValueError(f"no supported {kind}, see {directory}")
    recipe = directory / f"{kind}.txt"
    recipe.write_bytes(scenario(packages, items, args.eat, args.blocks))
    generated = time.monotonic()
    built = build_and_run(directory, packages, recipe, args, [e["jar"] for e in entries])
    end = time.monotonic()
    result = {
        "status": "pass", "output": str(directory), "releases": len(entries), "packages": len(packages),
        f"without_supported_{kind}": [r["port"] for r in reports if not r[kind]],
        kind: len(items),
        "skipped_declarations": sum(len(r["skipped"]) for r in reports),
        "seconds": {"extract": round(generated - start, 2), "build": round(built - generated, 2),
                    "verify": round(end - built, 2), "total": round(end - start, 2)},
    }
    if args.blocks:
        from port_blocks import STATE_COUNTS
        result["registered_states"] = sum(STATE_COUNTS[block["kind"]] for block in items.values())
        checks = f"{len(items)} block placement, drop and reload cases"
    else:
        result["foods_eaten"] = sum("minecraft:food" in r["components"] for r in items.values()) if args.eat else 0
        checks = f"{len(items)} inventory checks, {result['foods_eaten']} foods eaten"
    (directory / "summary.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    if args.json:
        print(json.dumps(result))
    else:
        print(f"PASS {len(packages)} native packages from {len(entries)} releases, {checks} in {result['seconds']['total']} s.")
        missing = len(result[f"without_supported_{kind}"])
        package_kind = "block" if args.blocks else "item"
        print(f"{missing} releases produced no {package_kind} package. "
              f"Skipped {result['skipped_declarations']} other recognized declarations. Custom behavior still needs review.")
        print(f"Evidence in {directory}")
    return 0
