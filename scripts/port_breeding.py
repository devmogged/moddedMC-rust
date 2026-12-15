"""Relate direct BreedGoal registrations to offspring factories and native birth checks."""

import re

from port_entities import ENTITY, TYPE, entity_holder
from port_spawns import resource

AGEABLE = ENTITY + "AgeableMob"
LEVEL = "Lnet/minecraft/world/level/Level;"
SIGNATURE = f"(Lnet/minecraft/server/level/ServerLevel;L{AGEABLE};)L{AGEABLE};"
GOAL = ENTITY + "ai/goal/BreedGoal"

# These carriers have no vanilla baby form in 26.3. Other carriers still need review.
SEPARATE_AGE = {"minecraft:bat", "minecraft:cod", "minecraft:frog", "minecraft:parrot"}


def factory(body, entity):
    """Only a complete, direct return of the registered species is safe to propose."""
    if body == [("INSTANCE",), ("ACONST_NULL",), ("ARETURN",)]:
        return "none"
    if len(body) not in (8, 9) or body[0] != ("INSTANCE",) or not (holder := entity_holder(*body[1:4])):
        return "review"
    level = body[4:-3]
    if level != [("LOAD", "1")] and not (
            len(level) == 2 and level[0] == ("LOAD", "0")
            and level[1] in {("INVOKEVIRTUAL", entity["class"], name, "()" + LEVEL)
                             for name in ("level", "m_9236_")}):
        return "review"
    if (body[-3] in {("INVOKEVIRTUAL", TYPE, name, f"({LEVEL})L{ENTITY}Entity;")
                     for name in ("create", "m_20615_")}
            and body[-2:] == [("CHECKCAST", AGEABLE), ("ARETURN",)]):
        return "same" if ".".join(holder[:2]) == entity["holder"] else "other"
    return "review"


def analyze(methods, hashes, classes, entities):
    species = {}
    for kind, entity in entities.items():
        owner = entity["class"]
        goals = [g for g in classes.get(owner, []) if g.get("constructor") == GOAL]
        if not goals:
            continue
        names = [n for n in ("getBreedOffspring", "m_142606_") if (owner, n, SIGNATURE) in methods]
        row = {"class": owner, "sha256": hashes.get(("class", owner + ".class")), "goals": goals,
               "factory": "review", "holder": entity["holder"]}
        if len(names) == 1:
            method = owner, names[0], SIGNATURE
            row.update(method=method, factory=factory(methods[method], entity))
        species[kind] = row
    return dict(species=species)


def draft(rule, carrier, source):
    """Preserve unrelated goals while withholding null, inherited and custom factories."""
    draft = dict(rule, carrier=carrier)
    if "BreedGoal" in rule["goals"]:
        if not source or source["factory"] != "same":
            draft["goals"] = [goal for goal in rule["goals"] if goal != "BreedGoal"]
        elif carrier in SEPARATE_AGE:
            draft["carrier_breeding"] = True
    return draft if draft["goals"] else None


def select(report, policy):
    """A reviewed native BreedGoal promises a same-kind child even for custom initialization."""
    selected = {}
    for kind, rule in sorted(policy.items()):
        if "BreedGoal" not in rule["goals"]:
            continue
        source = report["species"].get(kind)
        if not source or source["class"] != rule["class"].replace(".", "/"):
            raise ValueError(f"{kind}: breeding goal does not match a registered factory")
        if source["factory"] in {"none", "other"}:
            raise ValueError(f"{kind}: release does not return this species, review the breeding goal")
        carrier = rule.get("carrier")
        if carrier in SEPARATE_AGE and not rule.get("carrier_breeding"):
            raise ValueError(f"{kind}: {carrier} requires carrier_breeding for a baby")
        selected[kind] = dict(carrier=carrier, factory=source["factory"], sha256=source["sha256"])
    return selected


def load(_port, _row, chosen):
    return {k: v for k, v in chosen.items() if v["carrier"]}


def scenario(package, cases):
    if not cases or len(cases) > 64 or not re.fullmatch("[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("select a package with 1 to 64 breeding checks")
    area = f"1024 1024 {1023+16*min(len(cases), 8)} {1039+16*((len(cases)-1)//8)}"
    lines = [f"mods target/mods/{package}.mmc", "start", "cmd difficulty normal",
             "cmd gamerule minecraft:spawn_mobs false", "cmd time set noon", f"cmd forceload add {area}"]
    parents, births, saved = [], [], []
    for i, (kind, row) in enumerate(cases.items()):
        carrier = row["carrier"]
        if not resource(kind) or not re.fullmatch("minecraft:[a-z0-9_]+", carrier):
            raise ValueError(f"{kind}: expected a species and a vanilla carrier")
        col, line = i % 8, i // 8
        x, z = 1031 + col * 16, 1031 + line * 16
        # Keep prey outside a 32-block search even when the pens share a wall.
        y = 48 + (col % 3 + 3 * (line % 3)) * 32
        medium = "water" if carrier == "minecraft:cod" else "air"
        match = f"type={kind}"
        lines.extend([f"# @case {kind} birth setup", f"await-cmd 45 ^Test passed && execute if loaded {x} {y} {z}",
                      f"cmd fill {x-5} {y-1} {z-5} {x+5} {y+6} {z+5} minecraft:stone",
                      f"cmd fill {x-4} {y} {z-4} {x+4} {y+5} {z+4} minecraft:{medium}"])
        # Start in contact to isolate the birth from pathfinding and large hitboxes.
        parents.append(f"# @case {kind} birth setup")
        parents.extend([f'cmd summon {kind} {x}.5 {y} {z}.5 '
                        f'{{PersistenceRequired:1b,Tags:["adults"],Age:0,InLove:600}}'] * 2)
        births.extend([
            f"# @case {kind} birth check",
            rf"await-cmd 12 ^Test passed\. Count: 3$ && execute if entity @e[{match}]",
            rf"await-cmd 5 ^Test passed\. Count: 2$ && execute if entity @e[tag=adults,{match},nbt={{InLove:0}}]",
        ])
        child = f"@e[tag=!adults,{match},limit=1]"
        births.append(f"await-cmd 5 following entity data: -23[0-9]{{3}}$ && data get entity {child} Age")
        saved.extend([f"# @case {kind} birth reload",
                      f"await-cmd 30 following entity data: -23[0-9]{{3}}$ && data get entity {child} Age"])
    lines.extend(["# @shared setup", "cmd tick freeze", "await 10 The game is frozen", *parents,
                  "# @shared check", "cmd tick step 100", *births, "# @shared reload", "cmd save-all flush",
                  "await 30 Saved the game", "stop", "start", f"cmd forceload add {area}",
                  *saved, "# @shared cleanup", "reject (?i)panicked|trapped|failed to register", "stop"])
    return ("\n".join(lines) + "\n").encode()
