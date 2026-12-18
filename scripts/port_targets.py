"""Exercise native target transitions inferred from direct Java nearest-target registrations."""

import json
import re
from fnmatch import fnmatchcase

import port_goals
import port_mob_probe
import port_probe
from port_spawns import resource

PROBE = "port-target-probe"


def prepare(entries, directory, packages, patterns):
    reports, records, matched, seen = [], [], set(), set()
    if any("against" in e for e in entries):
        raise ValueError("--verify-targets takes the current release only, omit against")
    staged = port_probe.stage_releases(entries, directory, packages, PROBE, port_mob_probe.indexed(entries))
    for report, _, row in staged:
        checks, review = [], {}
        for kind, plan in sorted(port_goals.target_plans(row).items()):
            hits = {p for p in patterns if fnmatchcase(kind, p)}
            if patterns and not hits:
                continue
            if "review" in plan:
                review[kind] = plan
                continue
            if kind in seen or not resource(kind):
                raise ValueError(f"duplicate or invalid target test species {kind!r}")
            seen.add(kind)
            matched.update(hits)
            check = dict(id=kind, **plan)
            records.append(check)
            checks.append(check)
        reports.append(dict(report, review=review, checks=checks))
    if missing := set(patterns) - matched:
        raise ValueError(f"no supported target plan matched {min(missing)!r}, inspect --plan --json goals.targets")
    if not 1 <= len(records) <= 32:
        raise ValueError("select 1 to 32 supported target plans, inspect --plan --json goals.targets")
    # Keep the draft available even when a carrier fails the live check.
    draft = {r["id"]: r["draft"] for r in records}
    (directory / "target-rules.json").write_text(json.dumps(draft, sort_keys=True, indent=2) + "\n", encoding="utf-8")
    port_probe.build_probe(directory, PROBE, "targets", [record["id"] + "\n" for record in records])
    return reports, records


def transitions(record):
    # With a second target, force a switch away from an already acquired, closer mob.
    player = ("survival", "minecraft:player")
    other = ("creative", record["fallback"] or "none")
    return (other, player, other) if record["fallback"] else (player, other, player)


def commands(records, _support):
    lines = ["cmd difficulty normal", "cmd gamerule minecraft:spawn_mobs false", "cmd time set midnight",
             "botstart keeper", r"await 30 \[bot\] joined as keeper", "cmd gamemode creative keeper",
             "cmd effect give keeper minecraft:resistance infinite 4 true"]
    for i, row in enumerate(records):
        x = 8 + 32 * i
        lines.extend([f"# {row['id']}", "cmd gamemode creative keeper",
                      f"cmd tp keeper {x}.5 152 14.5", f"await-cmd 30 ^Test passed && execute if loaded {x} 152 8",
                      f"cmd fill {x-8} 151 0 {x+7} 151 15 minecraft:stone",
                      f"cmd fill {x-8} 152 0 {x+7} 167 15 minecraft:air",
                      f"cmd tp keeper {x}.5 152 14.5"])
        if fallback := row["fallback"]:
            lines.extend([f'cmd summon {fallback} {x}.5 152 5.5 {{NoAI:1b,Tags:["rival{i}"]}}',
                          f"await-cmd 5 ^Test passed && execute if entity @e[tag=rival{i},type={fallback}]",
                          f"cmd effect give @e[tag=rival{i}] minecraft:resistance infinite 4 true"])
        lines.extend([f"cmd port_check_targets {i} spawn", f"await 5 ^port_targets {i} spawned$"])
        for phase, (mode, target) in enumerate(transitions(row)):
            lines.extend([f"cmd gamemode {mode} keeper",
                          f"await-cmd 10 ^port_targets {i} {phase} {target}$ && port_check_targets {i} {phase}"])
        lines.extend([f"cmd port_check_targets {i} clear", f"await 5 ^port_targets {i} cleared$"])
        if fallback:
            lines.append(f"cmd kill @e[tag=rival{i}]")
    return lines + [r"reject (?i)panicked|trapped|failed to register|\[bot\] error", "bot quit"]


def apply_results(log, records):
    replies = re.findall(r"(?m)^  ok: port_targets (\d+) (\d+) (\S+)\s*$", log)
    expected = [(str(i), str(phase), target) for i, row in enumerate(records)
                for phase, (_, target) in enumerate(transitions(row))]
    if replies != expected:
        raise ValueError("missing, incorrect or out-of-order target transitions")
    verified = iter(replies)
    for row in records:
        observed = [dict(mode=mode, target=next(verified)[2]) for mode, _ in transitions(row)]
        row.update(status="verified", observed=observed)


def verify(entries, args):
    return port_probe.run("targets", PROBE, entries, args, prepare, apply_results, {"verified", "review"},
                          steps=commands)
