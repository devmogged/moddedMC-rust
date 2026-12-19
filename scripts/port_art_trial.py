"""Exercise the registration, staging and server projection of trusted native packages."""

import json
import shutil
import sys
import tempfile
import zipfile
from collections import Counter
from fnmatch import fnmatchcase
from pathlib import Path

import port_art
import port_model_report
import port_probe
import port_rig_art
import port_server
import port_sign_art
import port_state_models
import port_trial
from port_jar import MAX_MEMBER, decode, identifier, safe_path


def capture(directory, args, names, signs=(), *, states=()):
    """Demand a fresh native boot, and keep its pack and model report together."""
    recipe = directory / "models.txt"
    loaded = " && ".join(rf"moddedmc: loaded {name}\s" for name in sorted(names))
    positions = port_sign_art.placements(signs)
    appearances = {}
    probe = port_sign_art.scenario(positions)
    recipe.write_text(f"start\nawait-all 45 {loaded}\n{probe}stop\nreject-log (?i)panicked|failed to register\n",
                      encoding="utf-8")
    report, pack = directory / "native-models.json", directory / "served.zip"

    def save(run):
        cache = run / "cache/moddedmc"
        packs = list(cache.glob("resource-pack-*.zip"))
        if len(packs) != 1 or not (cache / report.name).is_file():
            raise ValueError(f"{directory}: expected the server model report and one resource pack")
        shutil.copyfile(cache / report.name, report)
        shutil.copyfile(packs[0], pack)
        if positions:
            appearances.update(port_sign_art.observe(run / "scenario.log", positions))
            (directory / "appearances.json").write_text(json.dumps(appearances, sort_keys=True, indent=2) + "\n",
                                                        encoding="utf-8")

    port_trial.build_and_run(directory, [], recipe, args, [], capture=save, fail_fast=True, packaged_art=True,
                             model_states=states)
    played = port_server.played(directory / "scenario.log")
    if played != {name: port_server.digest(directory / "mods" / f"{name}.mmc") for name in names}:
        raise ValueError(f"{directory}: native package hashes differ from the server log")
    return dict(pack=pack, report=report, packages=played, sha256=port_server.digest(pack),
                appearances=appearances)


def extend(package, files):
    """Only append missing models and textures to a trial copy. Never replace a supplied asset."""
    with zipfile.ZipFile(package, "a") as archive:
        port_art.namespaces(archive)
        added = {}
        for path, raw in sorted(files.items()):
            parts = path.split("/")
            if (len(parts) < 4 or parts[0] != "assets" or not all(identifier(part) for part in parts)
                    or not ((parts[2] in {"models", "blockstates"} and path.endswith(".json"))
                            or (len(parts) >= 5 and parts[2:4] == ["geckolib", "models"] and path.endswith(".geo.json"))
                            or (len(parts) >= 5 and parts[2:4] == ["geckolib", "animations"]
                                and path.endswith(".animation.json"))
                            or (parts[2] == "textures" and path.endswith((".png", ".png.mcmeta"))))):
                raise ValueError(f"unexpected staged path {path}")
            if path in archive.NameToInfo:
                if archive.getinfo(path).file_size != len(raw) or archive.read(path) != raw:
                    raise ValueError(f"{package.name} already supplies different bytes for {path}")
            else:
                added[path] = raw
        for path, raw in added.items():
            archive.writestr(zipfile.ZipInfo(path), raw, compress_type=zipfile.ZIP_DEFLATED)
    return added


def check_served(port, snapshot, selected, package, client=None, *, only_registered=False):
    try:
        return port_art.stage(port, [snapshot["pack"]], registered=snapshot["report"], select=selected,
                              served=True, available=True, packaged=package, signs=snapshot["appearances"],
                              client=client, only_registered=only_registered)[0]
    except ValueError as error:
        # An absent native display definition can prevent checking every item in that port.
        return dict(error=str(error), ready=[], review={})


def baseline(path):
    """Keep only previously verified IDs and their confirmed presentation requirements."""
    if safe_path(path).stat().st_size > MAX_MEMBER:
        raise ValueError("oversized art baseline")
    previous, digest = decode(path.read_bytes(), path)
    releases = previous.get("releases") if isinstance(previous, dict) else None
    if not isinstance(releases, dict) or not releases:
        raise ValueError("expected a prior art trial's results.json")

    def ids(values):
        if not isinstance(values, list) or not all(map(port_model_report.valid_id, values)):
            raise ValueError(f"invalid ID list in art baseline {path}")
        return set(values)

    required = {}
    for name, row in releases.items():
        if not identifier(name) or not isinstance(row, dict) or not isinstance(row.get("after"), dict):
            raise ValueError(f"invalid package in art baseline {path}")
        verified = ids(row.get("verified"))
        vanilla = ids(row.get("vanilla_only"))
        rigs = row["after"].get("rigs", {})
        if not isinstance(rigs, dict) or not vanilla <= verified:
            raise ValueError(f"invalid display data for {name} in art baseline")
        required[name] = {key: (key in vanilla, ids(rigs.get(key, []))) for key in verified}
    if not any(required.values()):
        raise ValueError("art baseline contains no verified registrations")
    return digest, required


def regressions(required, results):
    """A verified static fallback can conceal a missing rig, even for a single block state."""
    losses = {}
    for name, expected in sorted(required.items()):
        row = results.get(name, {})
        verified = set(row.get("verified", []))
        vanilla = set(row.get("vanilla_only", []))
        rigs = row.get("after", {}).get("rigs", {})
        for key, (stock, models) in sorted(expected.items()):
            if key not in verified:
                reason = "no longer verified"
            elif missing := models.difference(rigs.get(key, [])):
                reason = "missing rigs: " + ", ".join(sorted(missing))
            elif not stock and key in vanilla:
                reason = "now stock only"
            else:
                continue
            losses.setdefault(name, {})[key] = reason
    return losses


def state_expectations(ports, patterns):
    expected, extensions = {}, {}
    for port, jars in ports.values():
        path = port / port_state_models.RULES
        if not path.is_file():
            continue
        if len(jars) != 1:
            raise ValueError(f"{port}: select one release for reviewed block states")
        policy = decode(safe_path(path).read_bytes(), path)[0]
        reviewed = port_state_models.select(jars[0], policy)
        for key, states in reviewed["blocks"].items():
            if not patterns or any(fnmatchcase(key, pattern) for pattern in patterns):
                if key in expected:
                    raise ValueError(f"{key}: multiple ports claim block states")
                expected[key] = states
                if key in reviewed.get("native_extensions", {}):
                    extensions[key] = reviewed["native_extensions"][key]
    return expected, extensions


def verify(entries, args):
    if any("against" in entry for entry in entries):
        raise ValueError("--verify-art takes the current release only, omit against")
    client = port_art.ClientAssets(args.client_jar) if args.client_jar else None
    reference = baseline(args.art_baseline) if args.art_baseline else None
    parent = port_trial.ROOT / "cache/port-trials"
    parent.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="art-", dir=parent))
    print(f"Local art trial in {root}", flush=True, file=sys.stderr)
    ports, names = {}, set()
    first, last = root / "before", root / "after"
    (first / "mods").mkdir(parents=True)
    for entry in entries:
        port = Path(entry["port"]).resolve(strict=True)
        name = port_probe.package_name(port)
        if name not in ports:
            port_probe.stage_package(name, first, args.verify_art, "")
            ports[name] = port, []
            names.add(name)
        if ports[name][0] != port:
            raise ValueError(f"multiple port directories for {name}")
        ports[name][1].append(Path(entry["jar"]))
    for name in args.with_package:
        port_probe.stage_package(name, first, args.verify_art, "")
        names.add(name)
    server = port_trial.binaries(args)[0]
    binary = port_server.digest(server)
    targeted = bool(args.select)
    states, extensions = state_expectations(ports, args.select)
    before = capture(first, args, names, states=states)
    shutil.copytree(first / "mods", last / "mods")
    selections, ownership = {}, {}
    for name, (port, _) in ports.items():
        for path in (port / "resources/assets").iterdir():
            if path.is_dir() and path.name not in {"minecraft", "moddedmc"}:
                if ownership.setdefault(path.name, name) != name:
                    raise ValueError(f"ambiguous asset namespace {path.name}")
    patterns = args.select or [f"{ns}:*" for ns in ownership]
    original, keys = port_model_report.selection(before["report"], patterns, before["sha256"])
    signs = [key for key in keys if original["special"].get(key) in port_model_report.SIGNS]
    if signs:
        # Discover IDs before issuing commands. Use the same trusted packages in a fresh world.
        initial = before
        before = capture(first, args, names, signs, states=states)
        if (before["packages"] != initial["packages"]
                or port_model_report.selection(before["report"], patterns, before["sha256"])[0] != original):
            raise ValueError("native sign discovery inputs changed between boots")
    for key in keys:
        if not (name := ownership.get(key.split(":")[0])):
            raise ValueError(f"no selected port owns {key}")
        selections.setdefault(name, []).append(key)
    results = {}
    for name, selected in selections.items():
        port, sources = ports[name]
        result = results[name] = dict(registered=len(selected))
        result["before"] = check_served(port, before, selected, first / "mods" / f"{name}.mmc", client,
                                        only_registered=targeted)
        try:
            stage, files = port_art.stage(port, sources, registered=before["report"], select=selected,
                                          available=True, packaged=first / "mods" / f"{name}.mmc",
                                          signs=before["appearances"], client=client, only_registered=targeted)
            result["release"] = stage
            added = extend(last / "mods" / f"{name}.mmc", files)
            result["added"] = len(added)
            if added:
                port_art.write_pack(root / f"{name}.zip", added)
        except ValueError as error:
            result["error"] = str(error)
    after = capture(last, args, names, signs, states=states)
    if port_server.digest(server) != binary:
        raise ValueError("server changed during the art trial")
    final, _ = port_model_report.selection(after["report"], patterns, after["sha256"])
    if not original["packaged_only"] or not final["packaged_only"]:
        raise ValueError("expected server boots with release JAR fallbacks disabled")
    if states and ("states" not in original or "states" not in final):
        raise ValueError("rebuild the host to verify individual block model states")
    if any(original.get(k) != final.get(k) for k in ("items", "blocks", "special", "chests", "states")):
        raise ValueError("native registrations changed between boots")
    bindings = port_state_models.compare(states, final.get("states", {}), extensions)
    if before["appearances"] != after["appearances"]:
        raise ValueError("native sign appearances changed between boots")
    totals = Counter()
    for name, selected in selections.items():
        result = results[name]
        served = result["after"] = check_served(ports[name][0], after, selected, last / "mods" / f"{name}.mmc",
                                                 client, only_registered=targeted)
        seen = set(result["before"]["ready"])
        resolved = set(result.get("release", {}).get("ready", []))
        delivered = set(served["ready"])
        result["lost"] = sorted(seen - delivered)
        result["unsupported"] = sorted(set(selected) - resolved)
        result["undelivered"] = sorted(resolved - delivered)
        result["verified"] = [] if "error" in result else sorted(
            (resolved & delivered).difference(bindings["failed_blocks"]))
        result["vanilla_only"] = sorted(set(result["verified"]).intersection(served.get("vanilla", [])))
        totals.update(registered=len(selected), added=result.get("added", 0), before=len(seen), after=len(delivered),
                      errors=sum("error" in stage for stage in [result, result["before"], served]),
                      **{k: len(result[k]) for k in ("verified", "lost", "unsupported", "undelivered", "vanilla_only")})
        if not args.json:
            start = "unknown" if "error" in result["before"] else str(len(seen))
            print(f"{name}: {start} served before, {len(delivered)} after, "
                  f"{len(result['verified'])}/{len(selected)} verified.")
            for message in [result["before"].get("error"), result.get("error"), served.get("error")]:
                if message:
                    print(f"  {message}")
    verified = {key for row in results.values() for key in row["verified"]}
    clients = port_sign_art.clients(root, final["special"], verified.intersection(signs, final["items"]))
    rigs = {model for row in results.values() for key in row["verified"]
            for model in row["after"]["rigs"].get(key, [])}
    report = dict(output=str(root), server_sha256=binary, totals=dict(totals), releases=results, models=bindings,
                  selection=args.select or [],
                  signs=dict(selected=len(signs), observed=len(after["appearances"]), clients=clients),
                  rigs=dict(resolved=len(rigs), clients=port_rig_art.clients(root, rigs)),
                  packages=dict(before=before["packages"], after=after["packages"]))
    if client:
        report["client"] = client.identity
    losses = {}
    if reference:
        digest, required = reference
        losses = regressions(required, results)
        report["baseline"] = dict(sha256=digest, checked=sum(map(len, required.values())), regressions=losses)
    (root / "results.json").write_text(json.dumps(report, sort_keys=True, indent=2) + "\n", encoding="utf-8")
    if args.json:
        print(json.dumps(report, sort_keys=True))
    else:
        if states:
            print(f"{bindings['selectors']} release selectors, {bindings['matched_states']} matching native states, "
                  f"{len(bindings['unbound_states'])} without the release property, "
                  f"{len(bindings['missing'])} missing, {len(bindings['mismatched'])} mismatched.")
            for key in bindings["missing"][:5]:
                print(f"Missing block state {key}")
            for row in bindings["mismatched"][:5]:
                print(f"{row['state']}: expected {row['expected']}, registered {row['actual']}")
        for name, changes in losses.items():
            for key, reason in changes.items():
                print(f"{name} {key}: {reason}")
        if rigs:
            print(f"{len(rigs)} rig definitions checked. Run client-rigs-*.txt with MODDEDMC_TESTKIT_RIGS=1.")
        print(f"{totals['verified']} verified ({totals['vanilla_only']} vanilla only), "
              f"{totals['unsupported']} unsupported, {totals['undelivered']} undelivered, "
              f"{totals['lost']} lost, {len(bindings['failed_blocks'])} failed state checks, "
              f"{totals['errors']} asset errors. See {root / 'results.json'}")
    return int(not totals["registered"] or totals["verified"] != totals["registered"]
               or totals["lost"] > 0 or totals["errors"] > 0 or bool(losses)
               or bool(bindings["failed_blocks"]))
