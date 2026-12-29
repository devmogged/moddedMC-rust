"""Run a disposable read-only checker against prebuilt native packages."""

import fnmatch
import hashlib
import json
import re
import shutil
import time
import tomllib
import zipfile
from collections import Counter
from pathlib import Path

from port_conditions import MOD_ID
from port_jar import Release, decode, identifier, scaffold, write_files
from port_trial import build_and_run, new_workspace

CHUNK = 256


def package_name(port):
    manifest = port / "Cargo.toml"
    if not manifest.is_file():
        return port.name
    with manifest.open("rb") as file:
        package = tomllib.load(file).get("package")
    if not isinstance(package, dict) or not isinstance(package.get("name"), str):
        raise ValueError(f"expected package.name in {manifest}")
    return package["name"]


def java_ids(path, *, hashes=None):
    """Only combine references that declare distinct Java mods.

    A caller with verified release evidence must match exactly the consumed
    identity metadata members before parsing their declarations.
    """
    ids = set()
    with zipfile.ZipFile(path) as jar:
        names = jar.namelist()
        for name in ("fabric.mod.json", "META-INF/neoforge.mods.toml", "META-INF/mods.toml"):
            if hashes is not None and names.count(name) != int(("other", name) in hashes):
                raise ValueError(f"{path}: {name} metadata membership changed since release analysis")
            if name not in names:
                continue
            info = jar.getinfo(name)
            if hashes is not None and info.orig_filename != name:
                raise ValueError(f"{path}: {name} metadata membership changed since release analysis")
            if info.file_size > 1 << 20:
                raise ValueError(f"oversized {name} in {path}")
            raw = jar.read(name)
            if hashes is not None and hashlib.sha256(raw).hexdigest() != hashes["other", name]:
                raise ValueError(f"{path}: {name} metadata bytes changed since release analysis")
            if name.endswith(".json"):
                records = [decode(raw, name)[0]]
                key = "id"
            else:
                records = tomllib.loads(raw.decode("utf-8-sig")).get("mods")
                key = "modId"
            if not isinstance(records, list) or not records:
                raise ValueError(f"expected mod declarations in {path} ({name})")
            for record in records:
                mod = record.get(key) if isinstance(record, dict) else None
                if not isinstance(mod, str) or not MOD_ID.fullmatch(mod):
                    raise ValueError(f"invalid {key} in {path} ({name})")
                ids.add(mod)
    if not ids:
        raise ValueError(f"multiple jars for one port require Java mod metadata in {path}")
    return ids


def stage_package(name, directory, packages, probe):
    if not re.fullmatch("[a-z][a-z0-9_-]{0,62}", name) or not identifier(name) or name == probe:
        raise ValueError(f"invalid or reserved package {name!r}")
    target = directory / "mods" / f"{name}.mmc"
    if target.exists():
        raise ValueError(f"duplicate package {name}")
    shutil.copyfile(packages / target.name, target)
    with target.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def stage_releases(entries, directory, packages, probe, indexed):
    """Stage a trusted package once even when several Java releases share a port."""
    (directory / "mods").mkdir()
    ports = [Path(record["port"]).resolve() for record in entries]
    counts = Counter(ports)
    staged, seen_ids, seen_jars = {}, set(), set()
    for record, port, (release, data) in zip(entries, ports, indexed, strict=True):
        if port not in staged:
            name = package_name(port)
            staged[port] = name, stage_package(name, directory, packages, probe)
        name, package_hash = staged[port]
        if (port, release.sha256) in seen_jars:
            raise ValueError(f"duplicate release for {name}: {record['jar']}")
        seen_jars.add((port, release.sha256))
        if counts[port] > 1:
            ids = java_ids(record["jar"], hashes=release.hashes)
            if overlap := ids & seen_ids:
                raise ValueError(f"multiple releases of Java mod {min(overlap)}")
            seen_ids.update(ids)
        report = dict(package=name, package_sha256=package_hash, jar=record["jar"], sha256=release.sha256)
        yield report, release, data


def stage(entries, directory, packages, patterns, probe, accepts, *, normalize=True):
    matched = set()
    indexed = ((Release(record["jar"], normalize=normalize), None) for record in entries)
    for report, release, _ in stage_releases(entries, directory, packages, probe, indexed):
        paths = [p for p in release.data if accepts(p)]
        selected = set()
        for pattern in patterns or ["*"]:
            if found := fnmatch.filter(paths, pattern):
                selected.update(found)
                matched.add(pattern)
        yield report, release, sorted(selected)
    if missing := set(patterns) - matched:
        raise ValueError(f"no release path matched {min(missing)!r}")


def build_probe(directory, probe, name, rows, dependencies=b""):
    data = "".join(rows).encode()
    if not data or len(data) > 16 << 20:
        raise ValueError(f"select supported {name} entries with at most 16 MiB of probe data")
    port = directory / "crates" / probe
    files = scaffold(port)
    files[port / "Cargo.toml"] += dependencies
    files[port / "src/lib.rs"] = Path(__file__).with_name(f"port_{name}.rs.in").read_bytes()
    files[port / f"src/{name}.tsv"] = data
    write_files(files)


def loaded_packages(packages):
    return " && ".join(rf"moddedmc: loaded {p}\s" for p in dict.fromkeys(packages))


def scenario(name, reports, count, support=(), *, steps=None, reject_native_stop_errors=False):
    loaded = loaded_packages([r["package"] for r in reports] + list(support))
    # The console can accept commands before all of the mods have registered theirs.
    ready = rf"moddedmc: registered command /port_check_{name}\s"
    lines = ["start", f"await-all 30 {loaded} && {ready}", *(steps or commands(name, count)), "stop"]
    if reject_native_stop_errors:
        # Check both boots after the normal stop has drained server output. These
        # are native storage diagnostics, not network packet/flush errors.
        lines.append(r"reject-log (?-i:Failed to save|Failed flushing (?:chunk data|entity data|due regions)"
                     r"|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file"
                     r"|Failed to join map save task during shutdown)")
    return "\n".join(lines) + "\n"


def commands(name, count):
    # Replies can arrive out of order. One await-all collects them by index.
    responses = []
    for offset in range(0, count, CHUNK):
        size = min(count - offset, CHUNK)
        responses.append(f"port_{name} {offset // CHUNK} [A-Z]{{{size}}}$")
    return [f"cmd port_check_{name}", "await-all 30 " + " && ".join(responses)]


def responses(name, log, queries, results):
    replies = re.findall(rf"(?m)^  ok: .*?port_{name} (\d+) ([A-Z]+)\s*$", log)
    if len(replies) != (len(queries) + CHUNK - 1) // CHUNK:
        raise ValueError(f"incomplete {name} probe response")
    for index, (chunk, statuses) in enumerate(replies):
        expected = queries[index * CHUNK:(index + 1) * CHUNK]
        if int(chunk) != index or len(statuses) != len(expected) or set(statuses) - results.keys():
            raise ValueError(f"invalid {name} probe response for chunk {index}")
        for group, status in zip(expected, statuses):
            yield group, results[status]


def run(name, probe, entries, args, prepare, apply_results, success, *, changes=None, steps=None,
        reject_native_stop_errors=False):
    start = time.monotonic()
    directory = new_workspace(name + "-")
    packages = getattr(args, "verify_" + name)
    reports, queries = prepare(entries, directory, packages, args.select)
    support = {p: stage_package(p, directory, packages, probe) for p in args.with_package}
    recipe = directory / f"{name}.txt"
    staged = [directory / "mods" / f"{p}.mmc" for p in support]
    scenario_options = {"reject_native_stop_errors": True} if reject_native_stop_errors else {}
    script = scenario(name, reports, len(queries), support,
                      steps=steps(queries, staged) if steps else None, **scenario_options)
    recipe.write_text(script, encoding="utf-8")
    built = build_and_run(directory, [probe], recipe, args, [r["jar"] for r in reports])
    apply_results((directory / "scenario.log").read_text(encoding="utf-8"), queries)
    totals = Counter()
    for report in reports:
        counts = Counter(check["status"] for check in report["checks"])
        counts["review"] = len(report["review"])
        report["counts"] = counts
        if changes:
            report["changed_inputs"] = changes(report["checks"])
        totals.update(counts)
    gaps = sum(value for key, value in totals.items() if key not in success)
    result = dict(output=str(directory), packages=reports, support_packages=support,
                  counts=totals, distinct_checks=len(queries),
                  total_seconds=round(time.monotonic() - start, 2), server_seconds=round(time.monotonic() - built, 2))
    text = json.dumps(result, sort_keys=True, indent=2)
    (directory / "results.json").write_text(text, encoding="utf-8")
    if args.json:
        print(text)
    else:
        print(f"Checked {len(queries)} distinct {name.removesuffix('s')} queries in {result['total_seconds']} s.")
        counts = Counter(r["package"] for r in reports)
        for report in reports:
            label = report["package"]
            if counts[label] > 1:
                label += f" ({Path(report['jar']).name})"
            print(label, ", ".join(f"{n} {k}" for k, n in report["counts"].items() if n) or "no entries")
            for delta in report.get("changed_inputs", [])[:5]:
                print(f"  {delta['path']} with {delta['choice']}: {delta['baseline']} -> {delta['status']}")
        print(f"See {directory / 'results.json'} for individual checks and skipped files.")
    return int(gaps > 0)
