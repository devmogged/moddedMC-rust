"""Generate a clean-restart check for reviewed, single-item mob interactions.

One to three tamed, stationary mobs. Verify the Survival slot and total, an
observable effect, rejection on reload, and both sides of each timer boundary.
This is not a forced-exit test. No commands are copied from release metadata.
"""
import argparse
import hashlib
import re
import tomllib
from pathlib import Path

from port_jar import safe_path, write_files
from port_recovery import player_item_checks


def string(value, pattern):
    if not isinstance(value, str) or len(value) > 160 or not re.fullmatch(pattern, value):
        raise ValueError("invalid fixture token")
    return value


def validate(spec):
    required = {"name", "mod", "carrier", "tame", "ack", "case"}
    if not isinstance(spec, dict) or not required <= spec.keys() <= required | {"witness", "receipt"}:
        raise ValueError("expected a complete cooldown fixture")
    resource = r"[a-z0-9_.-]+:[a-z0-9_][a-z0-9_./-]*"
    field = r"[a-zA-Z_][a-zA-Z0-9_]*"
    message = r"[A-Za-z][A-Za-z 0-9_-]{0,62}"
    for key in ("name", "mod"):
        string(spec[key], r"[a-z][a-z0-9_-]{0,62}")
    string(spec["carrier"], r"minecraft:[a-z][a-z0-9_]*")
    string(spec["tame"], resource)
    string(spec["ack"], message)
    cases = spec["case"]
    if spec["carrier"] == "minecraft:air" or spec["tame"] == "minecraft:air":
        raise ValueError("missing carrier or taming item")
    if not isinstance(cases, list) or not 1 <= len(cases) <= 3:
        raise ValueError("expected one to three cases in the loaded arena")
    kinds, items, slots = set(), {spec["tame"], "minecraft:air"}, set()
    required = {"kind", "input", "counter", "ticks", "refusal", "state", "field", "before", "after"}
    for index, row in enumerate(cases):
        if not isinstance(row, dict) or not required <= row.keys() <= required | {"seed", "hand"}:
            raise ValueError("incomplete interaction case")
        for key in ("kind", "counter", "state", "input"):
            string(row[key], resource)
        string(row["field"], field)
        string(row["refusal"], message)
        if (row["kind"] in kinds or row["input"] in items
                or row["state"] == row["counter"]):
            raise ValueError("ambiguous interaction or non-unique input")
        slot = slot_for(index, row)
        if slot in slots:
            raise ValueError("each interaction must keep its own source slot")
        slots.add(slot)
        kinds.add(row["kind"])
        items.add(row["input"])
        if type(row["ticks"]) is not int or not 2 <= row["ticks"] <= 200:
            raise ValueError("invalid loaded-tick duration")
        before, after = row["before"], row["after"]
        if (type(before) is not type(after) or type(before) not in (bool, int)
                or before == after or not all(0 <= n < 2**31 for n in (before, after))):
            raise ValueError("expected a changed boolean or nonnegative int")
        if "seed" in row:
            seed = row["seed"]
            if (not isinstance(seed, dict) or seed.keys() != {"field", "value"}
                    or string(seed["field"], field) == row["field"]
                    or type(seed["value"]) is not int or not 1 <= seed["value"] < 2**31):
                raise ValueError("invalid auxiliary state")
    if "witness" in spec:
        witness = spec["witness"]
        if not isinstance(witness, dict) or witness.keys() != {"restore_actors", "sprint_end", "tag_cases"}:
            raise ValueError("expected explicit restore, sprint-end and tag witnesses")
        if type(witness["restore_actors"]) is not bool:
            raise ValueError("expected boolean restore witness")
        end_ticks = {row["ticks"] + offset for row in cases for offset in (-1, 0, 1)} - {1}
        validate_indices(witness["sprint_end"], end_ticks, "sprint-end")
        validate_indices(witness["tag_cases"], set(range(len(cases))), "tag case")
        if witness["tag_cases"] and not witness["sprint_end"]:
            raise ValueError("tag observations need a sprint-end checkpoint")
        if not (witness["restore_actors"] or witness["sprint_end"]):
            raise ValueError("empty witness configuration")

    if "receipt" in spec:
        validate_receipts(spec["receipt"], cases)


def validate_receipts(receipts, cases):
    if not isinstance(receipts, list) or not 1 <= len(receipts) <= 12:
        raise ValueError("expected one to twelve correlated receipts")
    boundaries = {row["ticks"] + offset for row in cases for offset in (-1, 0, 1)}
    checkpoints, holders, scores = [], set(), set()
    for row in receipts:
        if not isinstance(row, dict) or row.keys() != {"tick", "case", "holder", "score"}:
            raise ValueError("invalid correlated receipt")
        tick, slot, holder, score = (row[key] for key in ("tick", "case", "holder", "score"))
        if (type(slot) is not int or not 0 <= slot < len(cases)
                or type(tick) is not int or tick not in boundaries or not 2 <= tick <= cases[slot]["ticks"]
                or type(score) is not int or not 1 <= score <= 900):
            raise ValueError("unreachable correlated receipt")
        string(holder, r"sd_[a-z][a-z0-9_]{0,28}")
        if holder in holders or holder == "sd_receipt_control" or score in scores:
            raise ValueError("non-unique correlated receipt")
        checkpoints.append((tick, slot))
        holders.add(holder)
        scores.add(score)
    if checkpoints != sorted(set(checkpoints)):
        raise ValueError("duplicate or unordered correlated receipt")


def validate_indices(values, allowed, label):
    if (not isinstance(values, list) or len(values) > len(allowed)
            or any(type(value) is not int or value not in allowed for value in values)
            or values != sorted(set(values))):
        raise ValueError(f"invalid {label} witness")


def slot_for(index, row):
    hand = row.get("hand", "main")
    if hand not in ("main", "off"):
        raise ValueError("expected main or off hand")
    return -106 if hand == "off" else index


def nbt(value):
    return f"{int(value)}b" if type(value) is bool else str(value)


def remaining(row, ticks):
    return '{data:{"' + row["counter"] + '":{remaining:' + str(ticks) + '}}}'


def completed(tick):
    # The two live boots have variable game age. The day clock, set once while
    # frozen, measures the exact delta independently of the mobs' timers.
    receipt = 71000 + tick
    return (rf"await-cmd 30 ^Completed overworld game time {receipt}: [0-9]+ tick\(s\)$"
            f" && tick query completed {receipt}")


def daytime(tick):
    return rf"await-cmd 15 ^Timeline minecraft:day is at {6000 + tick} tick\(s\)$ && time query daytime"


def advance(previous, tick, sprint):
    if sprint:
        return [f"cmd tick sprint {tick - previous}t", r"await 90 commands\.tick\.sprint\.report"]
    return [f"cmd tick step {tick - previous}t", completed(tick), daytime(tick)]


def render(spec):
    validate(spec)
    rows = spec["case"]
    carrier = spec["carrier"]
    short = carrier.removeprefix("minecraft:")
    witness = spec.get("witness", {})
    watched = set(witness.get("sprint_end", []))
    receipts = {(row["tick"], row["case"]): (row["holder"], row["score"])
                for row in spec.get("receipt", [])}
    join = ["start", "botstart tester", r"await 45 \[bot\] joined as tester", "cmd op tester",
            "cmd tp tester 1031.5 100 1028.5", "cmd forceload add 1013 1013 1037 1037",
            "await-cmd 60 ^Test passed && execute if loaded 1013 100 1013 if loaded 1013 100 1037"
            " if loaded 1037 100 1013 if loaded 1037 100 1037"]
    steps = [f'mods target/mods/{spec["mod"]}.mmc',
             "# A clean restart, NOT a journal or process-interruption check.",
             *join, "cmd gamemode creative tester", "cmd gamerule minecraft:spawn_mobs false",
             "cmd time set noon", "cmd fill 1013 99 1013 1037 99 1037 minecraft:bedrock",
             "await 30 Successfully filled|No blocks were filled",
             "cmd fill 1013 100 1013 1037 110 1037 minecraft:air",
             "await 30 Successfully filled|No blocks were filled"]
    subjects, charges = [], []
    for slot, row in enumerate(rows):
        x = arena_x(slot)
        tag = f"care_{slot}"
        entity = f"@e[tag={tag},limit=1]"
        subjects.append(entity)
        item = row["input"]
        source = slot_for(slot, row)
        location = "weapon.offhand" if source < 0 else f"hotbar.{source}"
        charges.append(player_item_checks([dict(item=item, slot=source, before=3, after=2)]))
        value = f'{row["field"]}:{nbt(row["before"])}'
        if "seed" in row:
            value += f',{row["seed"]["field"]}:{row["seed"]["value"]}'
        data = f'moddedmc:{{mob:"{row["kind"]}"}},"{row["state"]}":{{{value}}}'
        buff = f'{{Tags:["{tag}"],PersistenceRequired:1b,NoAI:1b,data:{{{data}}}}}'
        steps.extend([f'# {row["kind"]}: hold the loaded counter still during setup.',
                      "cmd gamemode creative tester",
                      f"cmd summon {carrier} {x}.5 100 1025.5 {buff}",
                      f"cmd item replace entity tester hotbar.8 with {spec['tame']}",
                      *select(8), *approach(carrier, x), f"bot use-entity {short} {x}.5 100 1025.5 main",
                      f'await 15 {spec["ack"]}', "cmd item replace entity tester hotbar.8 with minecraft:air",
                      "cmd gamemode survival tester",
                      f"cmd item replace entity tester {location} with {item} 3",
                      charges[slot]["before"], *select(source),
                      read(entity, row["state"], row["field"], row["before"]),
                      f"bot use-entity {short} {x}.5 100 1025.5 {row.get('hand', 'main')}", charges[slot]["after"],
                      read(entity, row["state"], row["field"], row["after"]),
                      read(entity, row["counter"], "remaining", row["ticks"])])
    steps.extend(["# Save the real player in the same chunk as all subjects.",
                  "cmd tp tester 1031.5 100 1028.5", teleport_ack(1031),
                  "cmd save-all flush", "await 60 Saved the game", "bot quit", "stop", *join,
                  "cmd gamemode survival tester", "# Keep the same stacks. Do not replenish on reload."])
    for slot, (entity, row) in enumerate(zip(subjects, rows)):
        x = arena_x(slot)
        verify = [charges[slot]["after"], read(entity, row["state"], row["field"], row["after"]),
                  read(entity, row["counter"], "remaining", row["ticks"])]
        movement = approach(carrier, x)
        if witness.get("restore_actors"):
            movement.insert(2, restore_actor(carrier, slot, row, x))
        steps.extend([*movement, *select(slot_for(slot, row)), *verify,
                      f"bot use-entity {short} {x}.5 100 1025.5 {row.get('hand', 'main')}",
                      f'await 15 {row["refusal"]}', *verify])
    steps.append("# Run only the counted gameplay ticks, checking one remaining and then zero.")
    if receipts:
        steps.extend(receipt_setup(receipts))
    steps.extend(["cmd tick freeze", "await 10 The game is frozen"])
    # The observation and correlated-reply fixtures reproduce the original
    # sprint experiment. For normal checks, step without ever unfreezing.
    sprint = bool(witness or receipts)
    if not sprint:
        steps.extend([completed(0), "cmd gamerule minecraft:advance_time true", "cmd time set noon", daytime(0)])
    for entity in subjects:
        steps.append(f"cmd data merge entity {entity} {{NoAI:0b}}")
    # server_ai_step alternates full selection with running-goals-only ticks by
    # entity ID and age. A previously disabled goal can miss the first update.
    # Record that phase once; never infer it again or write to a live counter.
    steps.extend(["# Mark a skipped initial goal-selection tick per actor, at most once.",
                  *advance(0, 1, sprint)])
    for slot, row in enumerate(rows):
        parked = remaining(row, row["ticks"])
        steps.append(f"cmd execute if entity @e[tag=care_{slot},nbt={parked}] "
                     f"run tag @e[tag=care_{slot}] add care_warmup")
    previous = 1
    boundaries = {row["ticks"] + offset for row in rows for offset in (-1, 0, 1)}
    for tick in sorted(boundaries | {1}):
        if tick > previous:
            if tick in watched:
                steps.extend(clock_witness("before", rows, witness["tag_cases"]))
            steps.extend(advance(previous, tick, sprint))
            if tick in watched:
                steps.extend(clock_witness("after", rows, witness["tag_cases"]))
        for slot, row in enumerate(rows):
            if tick <= row["ticks"]:
                active = remaining(row, row["ticks"] - tick)
                delayed = remaining(row, row["ticks"] - tick + 1)
                query = (f"execute if entity @e[tag=care_{slot}] "
                         f"unless entity @e[tag=care_{slot},tag=!care_warmup,nbt=!{active}] "
                         f"unless entity @e[tag=care_{slot},tag=care_warmup,nbt=!{delayed}]")
                receipt = receipts.get((tick, slot))
                if receipt is None:
                    steps.append(f"await-cmd 15 ^Test passed$ && {query}")
                else:
                    steps.append(receipt_query(*receipt, guard=query))
            elif tick == row["ticks"] + 1:
                steps.append(read(subjects[slot], row["counter"], "remaining", 0))
        previous = tick
    steps.extend(["cmd tick unfreeze", "await 10 The game is running normally",
                  r"reject-log (?i)panicked|failed to register|\[bot\] error", "bot quit", "stop"])
    return ("\n".join(steps) + "\n").encode()


def receipt_query(holder, score, *, guard=None):
    query = f"scoreboard players get {holder} sd_timer"
    if guard is not None:
        query = f"{guard} run {query}"
    response = rf"^{holder} has {score} (?:\[sd_timer\]|sd_timer)$"
    return f"await-cmd 15 {response} && {query}"


def receipt_setup(receipts):
    # This scoreboard belongs to the fresh fixture, not to game/runtime state.
    # The getter is read-only; a failed, unrelated or stale sibling query cannot
    # produce another configured checkpoint's unique marker.
    yield "# Scratch-only correlated output controls; no gameplay state or timer writes."
    yield "cmd scoreboard objectives add sd_timer dummy"
    for holder, score in receipts.values():
        yield f"cmd scoreboard players set {holder} sd_timer {score}"
    yield "cmd scoreboard players set sd_receipt_control sd_timer 901"
    yield receipt_query("sd_receipt_control", 901)


def restore_actor(carrier, slot, row, x):
    return (rf"await-cmd 15 ^Test passed\. Count: 1$ && execute positioned {x}.5 100 1025.5"
            f" if entity @e[type={carrier},tag=care_{slot},distance=..1,nbt="
            '{data:{moddedmc:{mob:"' + row["kind"] + '"}}}]')


def clock_witness(side, rows, tag_cases):
    # Read-only receipts, not inferred clock synchronization or relaxed boundaries.
    steps = [f"# Observation-only {side} selected sprint; gameplay conditions unchanged.",
             r"await-cmd 8 ^(?:The game time is [0-9]+ tick\(s\)|The time is [0-9]+)$ && time query gametime"]
    for slot, row in enumerate(rows):
        steps.append("await-cmd 8 has the following entity data: -?[0-9]+$"
                     f' && data get entity @e[tag=care_{slot},limit=1] data."{row["counter"]}".remaining')
    for slot in tag_cases:
        steps.append(f"await-cmd 8 has the following entity data: .*care_{slot}"
                     f" && data get entity @e[tag=care_{slot},limit=1] Tags")
    return steps


def select(slot):
    if slot < 0:
        return []
    return [f"bot hotbar {slot}",
            f"await-cmd 15 ^Test passed$ && execute if data entity tester {{SelectedItemSlot:{slot}}}"]


def approach(carrier, x):
    return [f"cmd tp tester {x}.5 100 1028.5 180 0",
            teleport_ack(x),
            f"bot expect entity-within 20 {carrier} near {x}.5 100 1025.5 within 1 count 1",
            rf"await 22 \[bot\] expect entity ok {carrier}"]


def teleport_ack(x):
    return rf"await 15 \[bot\] teleported to Vector3 \{{ x: {x}\.5, y: 100\.0, z: 1028\.5 \}}"


def arena_x(slot):
    # All three stationary fixture subjects share one loaded chunk (64,64).
    # Keep enough separation for the witnessed small carrier without crossing
    # a chunk boundary during a fresh client join.
    return 1026 + slot * 5


def read(entity, compound, field, expected):
    return (f"await-cmd 15 has the following entity data: {nbt(expected)}$"
            f' && data get entity {entity} data."{compound}".{field}')


def header(body):
    return b"# Generated by scripts/port_mob_cooldowns.py " + hashlib.sha256(body).hexdigest().encode()


def generate(fixture, out, write):
    spec = tomllib.loads(safe_path(fixture).read_text(encoding="utf-8-sig"))
    body = render(spec)
    path = safe_path(out / (spec["name"] + ".txt"))
    data = header(body) + b"\n" + body
    if path.exists():
        old = path.read_bytes().replace(b"\r\n", b"\n")
        if old == data:
            return []
        line, _, previous = old.partition(b"\n")
        if write and line != header(previous):
            raise ValueError("refusing to overwrite a manual or edited scenario")
    if write:
        write_files({path: data})
    return [path.name]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    try:
        changed = generate(args.fixture, args.out, args.write)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(f"{len(changed)} scenario changes")
    return int(bool(changed) and not args.write)


if __name__ == "__main__":
    raise SystemExit(main())
