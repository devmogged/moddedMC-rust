"""Exercise a reviewed mob container's two transfer decisions and live round trip.

Local fixture only. Never synthesize commands from untrusted release strings.
Use --out tests/scenarios and --write once; omit --write to check for drift.
"""
import argparse
import hashlib
import re
import tomllib
from pathlib import Path

from port_jar import safe_path, write_files
from port_recovery import TRANSFER, player_item_checks


def validate(row):
    required = {"name", "mod", "carrier", "empty", "full", "component", "hand", "tag",
                "uuid", "identity", "health"}
    optional = {"payload", "bound", "marker", "kind", "size", "tame_item", "tame_ack", "creative_single_use", "air_release", "older_host_ack",
                "air_obstruction_ack", "air_recovery_key"}
    if not isinstance(row, dict) or not required <= row.keys() <= required | optional:
        raise ValueError("expected one complete mob container fixture")

    def check(keys, regex):
        for key in set(keys) & row.keys():
            value = row[key]
            if not isinstance(value, str) or len(value) > 192 or not re.fullmatch(regex, value):
                raise ValueError(f"invalid {key}")

    check(("name", "mod", "tag"), r"[a-z][a-z0-9_-]{0,62}")
    check(("carrier", "empty", "full", "component", "kind", "tame_item"), r"[a-z0-9_.-]+:[a-z0-9_./-]+")
    check(("payload", "bound"), r"[A-Za-z_][a-zA-Z_0-9]*")
    check(("identity", "tame_ack"), r"[A-Za-z0-9][A-Za-z0-9 _-]{0,47}")
    check(("older_host_ack", "air_obstruction_ack"), r"[A-Za-z0-9][A-Za-z0-9 _-]{0,119}")
    check(("air_recovery_key",), r"[a-z0-9_.-]+:[a-z0-9_./-]+")
    if "older_host_ack" in row and (not row.get("creative_single_use", False) or row.get("air_release", False)):
        raise ValueError("older host refusal is a unique ground release control")
    if row["hand"] not in ("main", "off") or not row["carrier"].startswith("minecraft:"):
        raise ValueError("expected main/off hand and a native carrier")
    if "creative_single_use" in row and type(row["creative_single_use"]) is not bool:
        raise ValueError("creative_single_use must be an explicit boolean")
    if "air_release" in row and type(row["air_release"]) is not bool:
        raise ValueError("air_release must be an explicit boolean")
    if row.get("air_release", False) and not (row.get("creative_single_use", False) and row.get("kind")):
        raise ValueError("air release needs an explicitly reviewed unique registered mob")
    if {"air_obstruction_ack", "air_recovery_key"} & row.keys() and not row.get("air_release", False):
        raise ValueError("air evidence requires an explicit air release")
    if ("tame_item" in row) != ("tame_ack" in row):
        raise ValueError("taming must specify an item and its acknowledgement together")
    if (not isinstance(row["uuid"], list) or len(row["uuid"]) != 4
            or any(type(n) is not int or not -(2**31) <= n < 2**31 for n in row["uuid"])
            or not any(row["uuid"])):
        raise ValueError("expected four signed UUID words")
    for key, start, stop in (("health", 1, 1024), ("marker", 1, 2**31 - 1), ("size", 0, 126)):
        if key in row and (type(row[key]) is not int or not start <= row[key] <= stop):
            raise ValueError(f"invalid {key}")
    if "bound" in row and row.get("payload") == row["bound"]:
        raise ValueError("expected separate payload and bound paths")
    if ("marker" in row and row["component"] == "minecraft:custom_data"
            and (row.get("payload") in (None, "Marker") or row.get("bound") == "Marker")):
        raise ValueError("container data cannot replace the control marker")
    if {"minecraft:air", "minecraft:diamond"} & {row["empty"], row["full"]}:
        raise ValueError("air and the control stack cannot be container items")


def render(row):
    validate(row)
    hand, carrier, tag = row["hand"], row["carrier"], row["tag"]
    empty, full = row["empty"], row["full"]
    slot, control = (-106, 0) if hand == "off" else (0, -106)
    held, other = ("weapon.offhand", "hotbar.0") if slot == -106 else ("hotbar.0", "weapon.offhand")
    uid = "[I; " + ", ".join(map(str, row["uuid"])) + "]"
    name, health = row["identity"], row["health"]
    player = f"tester Inventory[{{Slot:{slot}b}}].components"
    component = f'{player}."{row["component"]}"'
    payload = component + ("." + row["payload"] if "payload" in row else "")
    subject = f"@e[tag={tag},limit=1]"
    marker = row.get("marker")
    diamond = dict(item="minecraft:diamond", before=5, after=5, slot=control)
    # In a reusable binder the id never changes; in a bucket it does. For
    # distinct ids the absence check is an inventory total, not an empty hand.
    holder = dict(item=empty, before=1, after=int(empty == full), slot=slot)
    before = player_item_checks([diamond, holder])["before"]
    if empty == full:
        after = before
    else:
        before += "\n" + player_item_checks([dict(item=full, before=0, after=1)])["before"]
        after = player_item_checks([diamond, dict(item=empty, before=1, after=0),
                                    dict(item=full, before=0, after=1, slot=slot)])["after"]

    def observe(filled):
        where = payload if filled else subject
        checks = [after if filled else before]
        if filled:
            checks.append(f"await-cmd 10 ^Test passed$ && execute unless entity @e[tag={tag}]")
        else:
            checks.extend([rf"await-cmd 10 ^Test passed\. Count: 1$ && execute if entity @e[tag={tag}]",
                           f"await-cmd 10 ^Test passed$ && execute unless data entity {payload}"])
        if "bound" in row:
            path = f'{component}.{row["bound"]}'
            if filled:
                checks.append(f"await-cmd 10 following entity data: 1b$ && data get entity {path}")
            else:
                checks.append(f"await-cmd 10 ^Test passed$ && execute unless data entity {path}")
        if marker:
            checks.append(f'await-cmd 10 following entity data: {marker}$ && data get entity {player}."minecraft:custom_data".Marker')
        for key, value in (("UUID", uid), ("CustomName", f'"{name}"'), ("Health", f"{health}f")):
            target = f"{where}.{key}" if filled else f"{where} {key}"
            pattern = value.replace("[", r"\[").replace("]", r"\]")
            checks.append(f"await-cmd 10 following entity data: {pattern}$ && data get entity {target}")
        return "\n".join(checks)

    load = r"""await-cmd 40 ^Test passed$ && execute if loaded 1025 200 1025
botstart tester
await 30 \[bot\] joined as tester"""
    approach = (f"bot expect entity-within 15 {carrier} near 1027.5 200 1027.5 within 1 count 1\n"
                rf"await 20 \[bot\] expect entity ok {re.escape(carrier)}")
    interact = f"bot use-entity {carrier.split(':')[1]} 1027.5 200 1027.5"
    capture = f"{approach}\n{interact} {hand}"
    # The air-use item places five blocks along the horizontal view ray,
    # starting at the real player position, not the eye. A reconnect can leave
    # the player's feet fractionally below the floor top. Fly in a bounded
    # cleared volume, then witness the exact origin, ray and destination.
    air_origin = "\n".join([
        "bot fly on",
        "cmd tp tester 1027.5 204 1026.5 0 0",
        "await 10 Teleported tester",
        "bot look 0 0",
        "await-cmd 10 ^Test passed && execute positioned 1027.5 204 1026.5 if entity @a[name=tester,distance=..0.25] if loaded 1027 204 1031",
        r"await-cmd 10 following entity data: \[-?0(?:\.0+)?f, -?0(?:\.0+)?f\]$ && data get entity tester Rotation",
    ])
    clear_air = ("await-cmd 10 ^Test passed$ && execute if block 1027 204 1031 minecraft:air"
                 " if block 1026 204 1030 minecraft:air if block 1028 206 1032 minecraft:air")
    release = (f"{air_origin}\n{clear_air}\nbot use-item {hand}" if row.get("air_release", False)
               else f"bot use 1027 199 1027 up {hand} 0.5 1 0.5")
    nbt = [f'UUID:{uid}', f'Tags:["{tag}"]', f'CustomName:"{name}"', f'Health:{health}f',
           "PersistenceRequired:1b", "NoAI:1b"]
    if "kind" in row:
        nbt.append('data:{moddedmc:{mob:"' + row["kind"] + '"}}')
    if "size" in row:
        nbt.append(f'Size:{row["size"]}')
    stack = empty + (f"[minecraft:custom_data={{Marker:{marker}}}]" if marker else "")
    mod = row["mod"]
    steps = [f"mods target/mods/{mod}.mmc", "start", f"await 30 moddedmc: loaded {mod}",
             "cmd difficulty normal", "cmd time set midnight", "cmd gamerule minecraft:spawn_mobs false",
             "cmd forceload add 1024 1024 1034 1034", load,
             "cmd fill 1024 199 1024 1034 199 1034 minecraft:stone",
             "cmd fill 1024 200 1024 1034 208 1034 minecraft:air",
             "cmd gamemode creative tester", "cmd tp tester 1027.5 200 1029.5 180 0",
             "await 10 Teleported tester", f"cmd summon {carrier} 1027.5 200 1027.5 " + "{" + ",".join(nbt) + "}",
             "bot hotbar 0"]
    if "tame_item" in row:
        steps.extend([f'cmd item replace entity tester hotbar.0 with {row["tame_item"]}',
                      approach, interact + " main", f'await 10 {row["tame_ack"]}'])
    steps.extend(["cmd gamemode survival tester", f"cmd item replace entity tester {other} with minecraft:diamond 5",
                  f"cmd item replace entity tester {held} with {stack}", observe(False)])
    if row.get("creative_single_use", False):
        # Only opt in when the source really consumes the filled hand in Creative.
        # Ordinary renewable Creative buckets deliberately have different semantics.
        mode = "await-cmd 10 ^Test passed && execute if entity @a[name=tester,gamemode=creative]"
        boot = load.replace("await-cmd 40", "await-cmd 70").replace("await 30", "await 45") + "\n" + mode
        settle = ["cmd save-all flush", "await 90 Saved the game", "bot quit", "stop"]
        if "older_host_ack" in row:
            # A matching module on the earlier host must refuse Creative only,
            # preserve the filled hand and restore the original actor in Survival.
            survival = "await-cmd 10 ^Test passed && execute if entity @a[name=tester,gamemode=survival]"
            steps.extend([capture, observe(True), "cmd gamemode creative tester", mode,
                          release, "await 10 " + re.escape(row["older_host_ack"]), observe(True),
                          "cmd gamemode survival tester", survival, "wait 1", release, observe(False),
                          *settle, "start", load, survival, observe(False),
                          r"reject-log (?i)panicked|failed to commit|failed.*recovery|That position is not loaded|\[bot\] error",
                          "bot quit", "stop"])
            return ("\n".join(steps) + "\n").encode()
        prior, committed, retirement = TRANSFER
        intro = ["# Unique-pet Creative release: a filled binder and the restored original actor are a single transaction.",
                 "# Seed only the target and supplies. Taming, empty-binder capture and both releases use the bot.",
                 "# -Seed 7526"]
        steps.extend([capture, observe(True), "cmd gamemode creative tester", mode, *settle,
                      "", "# Before the decision must leave the filled hand and absent target untouched.",
                      f"start-crash {prior}", boot, observe(True)])
        if "air_obstruction_ack" in row:
            # Same real item-use path and held stack; prove a physically
            # obstructed release refuses without consuming or publishing.
            steps.extend([air_origin, "cmd fill 1026 203 1030 1029 207 1033 minecraft:stone",
                          "await 15 Successfully filled|No blocks were filled",
                          "await-cmd 10 ^Test passed$ && execute if block 1027 204 1031 minecraft:stone",
                          f"bot use-item {hand}", "await 10 " + re.escape(row["air_obstruction_ack"]),
                          observe(True), "cmd fill 1026 203 1030 1029 207 1033 minecraft:air",
                          "await 15 Successfully filled|No blocks were filled"])
        steps.extend([release, "await-crash 45",
                      f"expect injected process termination at {prior}", "",
                      "# After the decision, recovery publishes the original actor and clears just the binder data.",
                      f"start-crash {committed}", boot, observe(True), release, "await-crash 45",
                      f"expect injected process termination at {committed}"])
        for _ in range(2):
            steps.extend([f"recover-crash {retirement}", "await-crash 45",
                          f"expect injected process termination at {retirement}"])
        # The deterministic capture target intentionally saves NoAI. Its
        # deferred launch belongs to the ambient AI start, so an interrupted
        # release must preserve the marker until that actor really resumes.
        recovered = observe(False)
        resume = []
        if "air_recovery_key" in row:
            marker_path = f'data."{row["air_recovery_key"]}"'
            recovered += (f'\nawait-cmd 10 following entity data: 1b$ && data get entity {subject} NoAI'
                          f'\nawait-cmd 10 ^Test passed$ && execute if data entity {subject} {marker_path}')
            consumed = (f'await-cmd 10 ^Test passed$ && execute if entity {subject}'
                        f' unless data entity {subject} {marker_path}')
            resume = ["# Restore real AI after verifying the frozen marker survives retirement and a clean restart.",
                      f"cmd data merge entity {subject} {{NoAI:0b}}",
                      f"await 10 Modified entity data of {re.escape(name)}",
                      f"await-cmd 10 ^Test passed$ && execute if entity {subject} unless data entity {subject} NoAI",
                      "wait 2", consumed, observe(False),
                      *settle, "start", boot, consumed, observe(False)]
        steps.extend(["start", boot, recovered,
                      "# Retrying an ordinary use of the recovered empty binder must not publish an extra actor.",
                      "wait 1", release, "wait 1", recovered, *settle, "start", boot, recovered, *resume,
                      r"reject-log (?i)panicked|failed to commit|failed.*recovery|That position is not loaded|\[bot\] error",
                      "bot quit", "stop"])
        return ("\n".join(intro + steps) + "\n").encode()
    steps.extend(["cmd save-all flush", "await 60 Saved the game", "bot quit", "stop"])

    # A pre-decision crash must leave the original snapshot. Commit the very
    # same click on retry, then interrupt replay twice *before* retirement.
    prior, committed, retirement = TRANSFER
    for label, action, filled in (("Capture", capture, False), ("Release", release, True)):
        steps.extend(["", f"# {label}: before decision, after decision, interrupted replay twice."])
        for point in (prior, committed):
            steps.extend([f"start-crash {point}", load, observe(filled), action,
                          "await-crash 35", f"expect injected process termination at {point}", ""])
        for _ in range(2):
            steps.extend([f"recover-crash {retirement}", "await-crash 35",
                          f"expect injected process termination at {retirement}"])
        steps.extend(["", "start", load, observe(not filled), "bot quit", "stop"])

    steps.extend(["", "# A normal round trip on the recovered entity must still work.",
                  "start", load, observe(False), capture, observe(True), release, observe(False),
                  r"reject-log (?i)panicked|failed to commit|failed.*recovery|That position is not loaded|\[bot\] error",
                  "bot quit", "stop"])
    return ("\n".join(steps) + "\n").encode()


def header(body):
    return b"# Generated by scripts/port_mob_containers.py " + hashlib.sha256(body).hexdigest().encode()


def generate(spec, output, write):
    row = tomllib.loads(safe_path(spec).read_text(encoding="utf-8-sig"))
    body = render(row)
    path = safe_path(output / (row["name"] + ".txt"))
    data = header(body) + b"\n" + body
    if path.exists():
        old = path.read_bytes().replace(b"\r\n", b"\n")
        if old == data:
            return []
        line, _, contents = old.partition(b"\n")
        if write and line != header(contents):
            raise ValueError(f"{path}: refusing to overwrite a manual or edited scenario")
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
        for name in changed:
            print(name)
        print(f"{len(changed)} scenario changes")
        return int(not args.write and bool(changed))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
