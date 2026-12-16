"""Generate native transaction scenarios from one reviewed action and two outcomes."""

import argparse
import hashlib
import re
import tomllib
from pathlib import Path

from port_jar import safe_path, write_files

TRANSFER = ("host_before_transfer_commit", "host_after_transfer_commit", "host_before_transfer_retirement")
DROP = ("host_before_drop_entity_persist", "host_after_drop_entity_persist", "host_after_drop_retirement")


def balance_checks(rows):
    """Check conserved integer block fields, including stores captured inside a moving body."""
    if not isinstance(rows, list) or not 2 <= len(rows) <= 8:
        raise ValueError("expected two to eight balances")
    checks = {"before": [], "after": []}
    seen = set()
    deltas = []
    for row in rows:
        if not isinstance(row, dict) or row.keys() - {"pos", "path", "type", "before", "after"}:
            raise ValueError("invalid balance")
        pos, path, kind = row.get("pos"), row.get("path"), row.get("type", "int")
        if (not isinstance(pos, list) or len(pos) != 3
                or any(type(n) is not int or not -(2**31) <= n < 2**31 for n in pos)
                or not isinstance(path, str) or len(path) > 256
                or not re.fullmatch(r"\w+(?:\[\d*\])?(?:\.\w+(?:\[\d*\])?)*", path, re.ASCII)
                or kind not in ("int", "long")):
            raise ValueError("invalid balance location or numeric type")
        key = (tuple(pos), path)
        if key in seen:
            raise ValueError("duplicate balance")
        seen.add(key)
        suffix, limit = ("L", 2**63) if kind == "long" else ("", 2**31)
        coordinates = " ".join(map(str, pos))
        label = ", ".join(map(str, pos))
        for phase, steps in checks.items():
            value = row.get(phase)
            if type(value) is not int or not 0 <= value < limit:
                raise ValueError(f"invalid {phase} balance")
            steps.append(f"await-cmd 15 ^{label} has the following block data: {value}{suffix}$"
                         f" && data get block {coordinates} {path}")
        deltas.append(row["after"] - row["before"])
    if not any(deltas) or sum(deltas):
        raise ValueError("expected a nonzero, conserved transfer")
    return {phase: "\n".join(steps) for phase, steps in checks.items()}


def render(row):
    """Only local fixtures supply commands. Never take executable steps from release metadata."""
    if (set(row) - {"name", "mods", "prepare", "trigger", "before", "after", "success", "drop",
                    "names", "balances", "load", "resume"}
            or not isinstance(row.get("name"), str) or not re.fullmatch("[a-z][a-z0-9_-]{0,95}", row["name"])
            or not isinstance(row.get("mods"), list) or not row["mods"]
            or not all(isinstance(p, str) and re.fullmatch("[a-z][a-z0-9_-]{0,62}", p) for p in row["mods"])
            or type(row.get("drop", False)) is not bool):
        raise ValueError("expected a case name and native packages")
    points = ("normal", *TRANSFER, *(DROP if row.get("drop") else ()))
    names = row.get("names", {})
    if not isinstance(names, dict) or not names.keys() <= set(points):
        raise ValueError("unknown recovery boundary")
    checks = balance_checks(row["balances"]) if "balances" in row else {}
    resume = row.get("resume", False)
    load = row.get("load", "")
    if (not checks and ("load" in row or "resume" in row)) or not isinstance(load, str) or type(resume) is not bool:
        raise ValueError("expected balance checks, load steps and a boolean resume flag")

    def join(*parts):
        return "\n".join(part.strip() for part in parts if part.strip())

    blocks = {}
    for field in ("prepare", "trigger", "before", "after", "success"):
        source = row.get(field, "")
        if not isinstance(source, str) or (not source.strip() and (not checks or field in ("prepare", "trigger"))):
            raise ValueError(f"missing {field} steps")
        if checks:
            if field == "trigger":
                source = join(load, checks["before"], source)
            elif field == "prepare":
                source = join(load, source, checks["before"])
            elif field == "success":
                source = join(source, checks["after"])
            else:
                source = join(load, source, checks[field])
        if re.search(r"^\s*(?:mods|start|stop|crash|recover-crash|start-crash|await-crash|expect-crash)\b", source, re.I | re.M):
            raise ValueError(f"{field}: boot and injection steps belong to the generator")
        blocks[field] = source.strip()
    for field in ("before", "after", "success"):
        if not re.search(r"^\s*(?:await-cmd|await|expect|bot expect)\s", blocks[field], re.M):
            raise ValueError(f"{field}: expected an observation")
    mods = "mods " + " ".join(f"target/mods/{mod}.mmc" for mod in row["mods"])
    result = {}
    for point in points:
        suffix = names.get(point, point.removeprefix("host_").replace("_", "-"))
        if not isinstance(suffix, str) or not re.fullmatch("[a-z0-9][a-z0-9_-]{0,62}", suffix):
            raise ValueError(f"invalid suffix for {point}")
        path = f"{row['name']}-{suffix}.txt"
        if path in result:
            raise ValueError(f"duplicate scenario {path}")
        steps = [mods, "start", blocks["prepare"], "cmd save-all flush", "await 30 Saved the game", "stop", ""]
        if point == "normal":
            steps.extend(["start", blocks["trigger"], blocks["success"], "stop"])
        else:
            steps.extend([f"start-crash {point}", blocks["trigger"], "await-crash",
                          f"expect injected process termination at {point}"])
        outcome = blocks["before" if point == TRANSFER[0] else "after"]
        # The second boot detects a decision or ground output replayed after acknowledgement.
        for _ in range(2):
            steps.extend(["", "start"])
            if resume:
                # A powered-down machine can retry as soon as the chunk ticks.
                # Observe the saved decision first, then require exactly one live result.
                steps.extend(["cmd tick freeze", outcome, "cmd tick unfreeze", "wait 1", checks["after"]])
                outcome = blocks["after"]
            else:
                steps.append(outcome)
            steps.append("stop")
        steps.append(r"reject-log (?i)panicked|failed to commit|failed.*recovery|malformed durable world-drop|\[bot\] error:|That position is not loaded")
        body = ("\n".join(steps) + "\n").encode()
        result[path] = b"# Generated by scripts/port_recovery.py " + hashlib.sha256(body).hexdigest().encode() + b"\n" + body
    return result


def generate(spec, output, write):
    cases = render(tomllib.loads(safe_path(spec).read_text(encoding="utf-8-sig")))
    changed = {}
    for name, raw in cases.items():
        path = safe_path(output / name)
        if path.exists():
            old = path.read_bytes().replace(b"\r\n", b"\n")
            if old == raw:
                continue
            header, _, body = old.partition(b"\n")
            if write and header != b"# Generated by scripts/port_recovery.py " + hashlib.sha256(body).hexdigest().encode():
                raise ValueError(f"{path}: refusing to overwrite a manual or edited scenario")
        changed[path] = raw
    if write:
        write_files(changed)
    return sorted(p.name for p in changed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    try:
        changed = generate(args.fixture, args.out, args.write)
        for name in changed:
            print(name)
        print(f"{len(changed)} scenario changes")
        return int(not args.write and bool(changed))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
