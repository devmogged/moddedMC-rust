"""Keep the source of verified projects without taking ownership of handwritten code."""

import hashlib
import json

from port_jar import decode, safe_path, write_files
from port_trial import ROOT, workspace

LOCK = "release-lock.json"
STARTERS = {"Cargo.toml", "src/lib.rs"}


def digest(raw):
    return hashlib.sha256(raw.replace(b"\r\n", b"\n")).hexdigest()


def read(path):
    return safe_path(path).read_bytes()


def destination(root, package, write):
    if root.absolute() == ROOT:
        return root / "mods" / package
    # A separate Cargo workspace can be built and extended in place. Never
    # replace the user's workspace manifest, lockfile or dependency choices.
    marker = safe_path(root / ".port-projects")
    if not marker.exists():
        if root.exists() and any(root.iterdir()):
            raise ValueError(f"{root}: choose an empty projects directory")
        if write:
            root.mkdir(parents=True, exist_ok=True)
            workspace(root)
            write_files({marker: b"1\n"})
    elif read(marker) != b"1\n" or not safe_path(root / "Cargo.toml").is_file():
        raise ValueError(f"{root}: incomplete projects workspace")
    return root / "crates" / package


def snapshot(directory, report):
    """Use paths from this run's generator only. A saved lock never supplies a write path."""
    package = report["package"]
    source = directory / "crates" / package
    files = {}
    for name, expected in report["generated"].items():
        raw = read(source / name)
        if hashlib.sha256(raw).hexdigest() != expected:
            raise ValueError(f"generated source changed during verification: {name}")
        files[name] = raw
    files["tests/release.txt"] = read(directory / "gameplay.txt")
    if hashlib.sha256(files["tests/release.txt"]).hexdigest() != report["gameplay_sha256"]:
        raise ValueError("generated gameplay checks changed during verification")
    lock = dict(format=1, package=package, source=report["source"], sha256=report["sha256"],
                dependencies=report["dependencies"], items=sorted(report["items"]),
                blocks={k: v["kind"] for k, v in report["blocks"].items()},
                files={name: digest(raw) for name, raw in files.items()})
    if crops := report.get("crops"):
        lock["crops"] = {key: [spec["seed"], spec["max_age"]] for key, spec in crops.items()}
    if maps := report.get("item_maps"):
        lock["item_maps"] = sorted(f"{kind}/{key}" for kind, values in maps.items() for key in values)
    if report.get("effect_providers"):
        lock["effect_providers"] = report["effect_providers"]
    if report.get("creatures"):
        lock["creatures"] = {}
        for key, row in report["creatures"].items():
            binding = dict(carrier=row["carrier"], factory=row["class"])
            if egg := row.get("egg"):
                binding["egg"] = egg["id"]
                if (carrier := egg.get("carrier", "minecraft:pig_spawn_egg")) != "minecraft:pig_spawn_egg":
                    binding["egg_carrier"] = carrier
            lock["creatures"][key] = binding
    return files, lock


def compatible(old, new, against):
    optional = {"creatures", "effect_providers", "item_maps", "crops"}
    if (not isinstance(old, dict) or old.keys() - optional != new.keys() - optional or old["format"] != 1
            or not isinstance(old.get("item_maps", []), list)
            or not all(isinstance(key, str) for key in old.get("item_maps", []))
            or not isinstance(old.get("effect_providers", []), list)
            or not isinstance(old.get("crops", {}), dict)
            or not isinstance(old.get("creatures", {}), dict)
            or not isinstance(old["items"], list) or not all(isinstance(k, str) for k in old["items"])
            or not isinstance(old["blocks"], dict) or not isinstance(old["files"], dict)
            or not isinstance(old["sha256"], str)):
        raise ValueError(f"invalid {LOCK}")
    if old["package"] != new["package"] or old["source"] != new["source"]:
        raise ValueError("upstream project identity changed")
    if old["sha256"] != new["sha256"] and old["sha256"] != against:
        raise ValueError(f"provide the recorded release as against ({old['sha256']})")
    if removed := set(old["items"]) - set(new["items"]):
        raise ValueError(f"review removed item {min(removed)} before updating saved worlds")
    if retired := set(old.get("item_maps", [])) - set(new.get("item_maps", [])):
        raise ValueError(f"review retired item map entry {min(retired)}")
    for effect in old.get("effect_providers", []):
        # A rebuilt provider may change its digest. Rebinding a released field to
        # different gameplay needs review even when the consuming JAR is unchanged.
        if not isinstance(effect, dict) or "id" not in effect:
            raise ValueError(f"invalid {LOCK}")
        if not any(all(row.get(k) == v for k, v in effect.items() if k != "sha256")
                   for row in new.get("effect_providers", [])):
            raise ValueError(f"review changed effect binding {effect['id']} before updating")
    for key, binding in old.get("creatures", {}).items():
        if key not in new.get("creatures", {}) or binding != new["creatures"][key]:
            raise ValueError(f"review removed or changed creature binding {key} before updating saved worlds")
    for key, binding in old.get("crops", {}).items():
        if key not in new.get("crops", {}) or binding != new["crops"][key]:
            raise ValueError(f"review removed or changed crop states or seed for {key} before updating saved worlds")
    for key, kind in old["blocks"].items():
        if key not in new["blocks"] or new["blocks"][key] != kind:
            raise ValueError(f"review removed or changed block states for {key} before updating saved worlds")
    if removed := old["files"].keys() - new["files"].keys():
        raise ValueError(f"review retired file {min(removed)} before updating")


def sync(root, directory, report, write):
    files, lock = snapshot(directory, report)
    port = destination(root, report["package"], write)
    record = safe_path(port / LOCK)
    previous = {}
    if port.exists():
        if not record.exists():
            raise ValueError(f"{port}: refusing to adopt an existing port")
        old, _ = decode(read(record), record)
        compatible(old, lock, report.get("against_sha256"))
        previous = old["files"]

    # Check every file before touching any of them. The two entry points are
    # starting points for the developer. Preserve edits while their template
    # stays the same, and stop if a new kind of registration needs wiring.
    pending, custom = {}, []
    for name, raw in files.items():
        path = safe_path(port / name)
        if name not in previous:
            if path.exists():
                raise ValueError(f"new generated file collides with {path}")
            pending[path] = raw
            continue
        if not path.is_file():
            raise ValueError(f"missing generated file {path}")
        current = digest(read(path))
        expected = lock["files"][name]
        if current == expected:
            continue
        if current != previous[name]:
            if name in STARTERS and previous[name] == expected:
                custom.append(name)
                continue
            raise ValueError(f"locally edited {path}")
        pending[path] = raw

    content = (json.dumps(lock, sort_keys=True, indent=2) + "\n").encode()
    if not record.exists() or digest(read(record)) != digest(content):
        pending[record] = content
    if write:
        write_files(pending)
    return dict(directory=str(port), changes=[p.relative_to(port).as_posix() for p in pending],
                preserved=custom, written=bool(write and pending))
