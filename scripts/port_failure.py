"""Explain Native assertions using only the failed claim's admitted fixture bytes."""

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


def frozen_source(root, digest, spec, revision, first):
    """Avoid mixing in a newer worktree or trusting absolute paths in a copied receipt."""
    name, source = first["case"], first["source"]
    if not native_batch.CASE.fullmatch(name):
        return None
    scene = f"tests/scenarios/{name}.txt"
    fragment = FRAGMENT.fullmatch(source)
    if source != scene and not fragment:
        return None
    pin = spec["manifest"]["sha256"]
    if not native_batch.STAMP.fullmatch(pin):
        return None
    path = root / "run/importer-cohorts" / digest / spec["id"] / "native.json"
    manifest = cohort.read_json(safe_path(path), pin)
    native_batch.validate(manifest)
    if manifest["revision"] != revision or not any(c["name"] == name for c in manifest["cases"]):
        return None
    batch = root / "run/native-batches" / cohort.digest_obj(manifest)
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
    checks, budget = [], 4096
    for clause in guards:
        if len(checks) == 32 or len(clause) > budget:
            break
        checks.append(dict(condition=clause, **({"also_at": seen[clause]} if clause in seen else {})))
        budget -= len(clause)
    return dict(marker=marker, conditions=checks, omitted=len(guards) - len(checks),
                advice="Inspect each condition separately. also_at only identifies an earlier line in this file.")
