"""Explain gameplay assertions using only the failed claim's admitted fixture bytes."""

import hashlib
import re

import importer_cohort as cohort
import native_batch
from port_jar import safe_path

# Only direct conditions followed by a plain marker. Never suggest replaying an arbitrary run suffix.
GUARD = re.compile(r"(?:if|unless) (?:(?:data (?:entity|storage) \S+|(?:data )?block \S+ \S+ \S+) \S+|"
                   r"entity \S+|loaded \S+ \S+ \S+) ")
MARKER = re.compile(r"run say ([a-zA-Z0-9_.:-]{1,160})")
FRAGMENT = re.compile(r"tests/fixtures/scenario-steps/([a-z][a-z0-9_-]{0,79})\.txt")
INVENTORY = re.compile(r"await \d+(?:\.\d+)? \^\\\[bot\\\] expect inventory ok slot "
                       r"(\d+) minecraft:([a-z0-9_]+) (\d+)\$")


def conditions(step):
    if len(step) > 8192 or not step.startswith("await-cmd "):
        return None
    query = step.partition(" && ")[2]
    if not query.startswith("execute "):
        return None
    return marker_conditions(query)


def marker_conditions(query):
    pos = len("execute ")
    guards = []
    while match := GUARD.match(query, pos):
        # A quoted value spanning tokens could itself contain an apparent condition.
        clause = match[0][:-1]
        if any(token.count('"') % 2 or token.count("'") % 2 or "\\" in token
               or token.count("[") != token.count("]") or token.count("{") != token.count("}")
               for token in clause.split()):
            return None
        guards.append(clause)
        pos = match.end()
    marker = MARKER.fullmatch(query, pos)
    return (marker[1], guards) if marker and guards else None


def stock_conditions(root, case, task, first):
    """Recover a truncated console command only from the matching, pinned stock fixture."""
    import port_clients

    previous = first.get("previous") or ""
    number = first["console"].get("line")
    pin = (task.get("fixture_sha256") or {}).get(case)
    if (not pin or not case or not cohort.CLIENT.fullmatch(case) or type(number) is not int or number < 1
            or not previous.startswith("cmd execute ")):
        return {}
    try:
        with safe_path(root / "tests/client" / (case + ".txt")).open("rb") as stream:
            raw = stream.read((8 << 20) + 1)
        if len(raw) > 8 << 20 or hashlib.sha256(raw).hexdigest() != pin:
            return {}
        lines = raw.decode("utf-8-sig").splitlines()
    except (ValueError, OSError, RuntimeError):
        return {}
    if number > len(lines):
        return {}
    command = lines[number - 1].strip()
    if (len(command) > 8192 or command[:300] != previous or not command.isprintable()
            or port_clients._PRIVATE.search(command)):
        return {}
    parsed = marker_conditions(command[4:])
    if not parsed or first.get("step") not in ("expect " + parsed[0] + "$", r"expect \b" + parsed[0] + "$"):
        return {}
    marker, guards = parsed
    return guard_summary(marker, guards, {})


def native_receipt(root, digest, spec, revision, name):
    pin = spec["manifest"]["sha256"]
    if not native_batch.STAMP.fullmatch(pin):
        raise ValueError("invalid manifest pin")
    path = root / "run/importer-cohorts" / digest / spec["id"] / "native.json"
    manifest = cohort.read_json(safe_path(path), pin)
    native_batch.validate(manifest)
    if manifest["revision"] != revision or not any(c["name"] == name for c in manifest["cases"]):
        raise ValueError("wrong case or revision")
    batch = root / "run/native-batches" / cohort.digest_obj(manifest)
    return manifest, batch


def frozen_source(root, digest, spec, revision, first):
    """Avoid mixing in a newer worktree or trusting absolute paths in a copied receipt."""
    name, source = first["case"], first["source"]
    if not native_batch.CASE.fullmatch(name):
        return None
    scene = f"tests/scenarios/{name}.txt"
    fragment = FRAGMENT.fullmatch(source)
    if source != scene and not fragment:
        return None
    _, batch = native_receipt(root, digest, spec, revision, name)
    admitted = cohort.read_json(safe_path(batch / "admitted.json"))
    if admitted["revision"] != revision:
        return None

    def lines(relative):
        with safe_path(batch / "snapshot" / relative).open("rb") as stream:
            raw = stream.read((8 << 20) + 1)
        if len(raw) > 8 << 20 or b"\0" in raw:
            raise ValueError("invalid fixture")
        blob = hashlib.sha1(f"blob {len(raw)}\0".encode("ascii") + raw).hexdigest()
        if admitted["blobs"][relative] != blob:
            raise ValueError("snapshot differs from the admitted Git blob")
        return raw.decode("utf-8-sig").splitlines()

    if fragment and not any(line.split() == ["steps", fragment[1]] for line in lines(scene)):
        return None
    number = first["line"]
    if type(number) is not int or number < 1:
        return None
    content = lines(source)
    if number > len(content) or content[number - 1].strip()[:240] != first["step"]:
        return None
    return content[:number]


def input_pins(root, digest, spec, revision, case, task):
    """Read recorded identities only. Absolute paths in the original plan may belong to another worker."""
    def stamp(value):
        return value if isinstance(value, str) and native_batch.STAMP.fullmatch(value) else None

    def file(record):
        return stamp(record.get("sha256")) if isinstance(record, dict) else None

    if spec["kind"] == "native":
        manifest, batch = native_receipt(root, digest, spec, revision, case)
        row, = (c for c in manifest["cases"] if c["name"] == case)
        runner = "python" if manifest["version"] == 3 else "pwsh"
        fields = dict(seed=row["seed"], runner=manifest["version"], interpreter=stamp(manifest[runner + "_sha256"]),
                      fixture=None, runner_script=None)
        try:
            admitted = cohort.read_json(safe_path(batch / "admitted.json"))
            if admitted["revision"] == revision:
                for key, path in (("fixture", f"tests/scenarios/{case}.txt"),
                                  ("runner_script", native_batch.FAST_RUNNER if runner == "python" else native_batch.RUNNER)):
                    value = admitted["blobs"].get(path)
                    if isinstance(value, str) and re.fullmatch("[a-f0-9]{40}", value):
                        fields[key] = value
        except (ValueError, OSError, TypeError, KeyError, AttributeError, RuntimeError):
            pass
        kit = manifest
    else:
        names = spec.get("scenarios") or [spec["scenario"]]
        if case not in names:
            raise ValueError("case absent from stock task")
        rig, kit = spec["rig"], spec["kit"]
        fields = dict(harness=file(spec["harness"]), companion=file(rig.get("companion")),
                      java=file(rig.get("java")), pwsh=file(rig.get("pwsh")), rigs=spec["rigs"],
                      fixture=stamp(task.get("fixture_sha256", {}).get(case)), preceding_cases=names[:names.index(case)])
    packages = kit.get("packages")
    if (not isinstance(packages, dict) or not packages
            or not all(native_batch.MOD.fullmatch(name) and stamp(value) for name, value in packages.items())):
        packages = None
    assets = kit.get("asset_jars")
    return dict(fields, server=file(kit.get("server")), bot=file(kit.get("bot")), packages=packages,
                asset_jars=list(map(file, assets)) if isinstance(assets, list) and all(map(file, assets)) else None)


def compare(left, right, case):
    """Compare the same case in two failed claims. A matching prefix is not a complete command."""
    result = dict(changed=[], same=[], unknown=[])
    observations = []
    for root, digest, revision, spec, task, first in (left, right):
        fields = dict(revision=revision)
        for key in ("line", "step", "reason", "previous", "replies", "launcher_signal"):
            if key in first:
                fields["recorded_" + key] = first[key]
        try:
            fields.update(input_pins(root, digest, spec, revision, case, task))
        except (ValueError, OSError, TypeError, KeyError, AttributeError, RuntimeError, OverflowError):
            result["unknown"].append("current_inputs" if not observations else "prior_inputs")
        observations.append(fields)
    now, before = observations
    for key in sorted(now.keys() | before.keys()):
        if now.get(key) is None or before.get(key) is None:
            result["unknown"].append(key)
        elif now[key] == before[key]:
            result["same"].append(key)
        else:
            result["changed"].append(key)
            if key == "packages":
                a, b = now[key], before[key]
                delta = sorted(k for k in a.keys() | b.keys() if a.get(k) != b.get(k))
                result["package_changes"] = delta[:12]
                result["omitted_packages"] = max(0, len(delta) - 12)
            elif key == "seed":
                result["seed"] = dict(current=now[key], prior=before[key])
    result["prior_task"] = right[3]["id"]
    result["scope"] = "Recorded fields only. Steps can be truncated. Fixture covers only the main script."
    return result


def explain(root, digest, spec, revision, first):
    """Return diagnostic leads, never an alternative fixture or a successful result."""
    replies = first.get("replies") or []
    if any("Invalid NBT path element" in str(r) for r in replies):
        return dict(advice="The server rejected an NBT path. Check the path grammar before debugging state.")
    if any("[bot] error:" in str(r) for r in replies):
        return dict(advice="Check the preceding bot action and its error before changing the assertion.")
    step = first.get("step")
    if not isinstance(step, str):
        return {}
    if ((first.get("previous") or "").startswith("cmd tick sprint ") and "sprint" in step
            and any("The game is sprinting" in str(reply) for reply in replies)):
        return dict(advice="Sprint started. Check the completion message and Bot connection before the next assertion.")
    if "data get entity " in step and step.endswith(" UUID"):
        try:
            native_batch.check_uuid_assertion(step, "fixture", first.get("line", "?"))
        except ValueError as error:
            return dict(advice=str(error))
    if match := INVENTORY.fullmatch(step):
        # Stack::check prints the registry key for vanilla items. Custom items use their model ID.
        if f"[bot] expect inventory ok slot {match[1]} {match[2]} {match[3]}" in replies:
            return dict(advice="The bot reported this slot, item and count with the bare vanilla registry key. "
                        "Check the expected minecraft: prefix against Stack::check in moddedmc-bot.")
    if not step.startswith("await-cmd ") or " && execute " not in step:
        return {}
    try:
        lines = frozen_source(root, digest, spec, revision, first)
    except (KeyError, TypeError, ValueError, OSError, RuntimeError, AttributeError, OverflowError):
        lines = None
    if not lines:
        return dict(snapshot_issue="No matching admitted fixture. Inspect the original Native claim.") if len(step) == 240 else {}
    text = lines[-1].strip()
    parsed = conditions(text)
    if not parsed:
        return dict(frozen_step=text[:1024], truncated=len(text) > 1024) if len(text) > len(step) else {}
    marker, guards = parsed
    seen = {}
    for i, line in enumerate(lines[:-1], 1):
        if earlier := conditions(line.strip()):
            for clause in earlier[1]:
                seen[clause] = i
    return guard_summary(marker, guards, seen)


def guard_summary(marker, guards, seen):
    checks, budget = [], 4096
    for clause in guards:
        if len(checks) == 32 or len(clause) > budget:
            break
        checks.append(dict(condition=clause, **({"also_at": seen[clause]} if clause in seen else {})))
        budget -= len(clause)
    return dict(marker=marker, conditions=checks, omitted=len(guards) - len(checks),
                advice="Inspect each condition separately. also_at only identifies an earlier line in this file.")
