"""Turn reviewed release food predicates into Survival interactions, never into breeding authority."""

import fnmatch
import re

from port_jar import Release, decode, reason, safe_path, tag_member
from port_spawns import resource


def members(release, tag):
    """Pick examples from unconditional required contributions. The server checks effective membership."""
    pending, seen = [tag], set()
    while pending:
        name = pending.pop()
        if name in seen:
            continue
        seen.add(name)
        path = name.replace(":", "/tags/item/") + ".json"
        if path not in release.data:
            continue
        data = release.data[path][0]
        if reason(path, data, set()):
            continue
        for entry in data["values"]:
            item, required = tag_member(entry)
            if not required:
                continue
            if item.startswith("#"):
                pending.append(item[1:])
            else:
                yield item


def foods(release, rule):
    if "items" in rule:
        yield from rule["items"]
    else:
        tag, = rule["tags"]
        yield from members(release, tag)


def select(policy, chosen, release):
    if not isinstance(policy, dict) or not policy:
        raise ValueError("expected a nonempty map of adult feeding checks")
    cases = {}
    for kind, row in sorted(policy.items()):
        if (not resource(kind) or not isinstance(row, dict) or row.keys() != {"carrier", "feed", "reject"}
                or not all(map(resource, row.values())) or not re.fullmatch(r"minecraft:[a-z0-9_]+", row["carrier"])
                or "minecraft:air" in row.values()):
            raise ValueError(f"{kind}: expected a vanilla carrier, food and negative control")
        if "food" not in chosen.get(kind, {}):
            raise ValueError(f"{kind}: no selected release food predicate")
        rule = chosen[kind]["food"]
        items = set(foods(release, rule))
        if row["feed"] not in items or row["reject"] in items:
            raise ValueError(f"{kind}: check the food and control against the release predicate")
        cases[kind] = dict(row, tag=rule["tags"][0] if "tags" in rule else None)
        taming = chosen[kind].get("taming", {})
        if taming.get("item") == row["reject"]:
            raise ValueError(f"{kind}: control is a taming item")
        if rule.get("tamed_only"):
            cases[kind]["tamed_only"] = True
        if taming.get("item") == row["feed"]:
            cases[kind]["tames_first"] = True
        elif taming and not rule.get("tamed_only"):
            cases[kind]["treat"] = taming["item"]
    return cases


def load(port, row, chosen):
    path = safe_path(port / "diet-checks.json")
    policy = decode(path.read_bytes(), path)[0]
    release = Release(row["jar"], normalize=False)
    if release.sha256 != row["sha256"]:
        raise ValueError("release changed during feeding analysis")
    return select(policy, chosen, release)


def filter_cases(checks, patterns, matched):
    selected = set()
    for pattern in patterns:
        if found := fnmatch.filter(checks, pattern):
            matched.add(pattern)
            selected.update(found)
    return {k: v for k, v in checks.items() if k in selected}


def owner_field(carrier):
    # A different owner isolates feeding from owner-only commands.
    native = ("minecraft:cat", "minecraft:parrot", "minecraft:wolf", "minecraft:horse")
    return "Owner" if carrier in native else '"moddedmc:PetOwner"'


def client_scenario(cases):
    lines = ["seed 12345", "area -6 145 -6 6 160 6", "properties gamemode=survival",
             "gamerules deterministic", "start", "cmd difficulty normal", "cmd time set noon",
             "cmd fill -6 149 -6 6 149 6 minecraft:stone", "cmd fill -6 150 -6 6 157 6 minecraft:air",
             "client join", 'client wait_resource_pack {"required":true,"timeout_ms":60000}',
             'client camera {"pos":[0.5,150,-1.5],"yaw":0,"pitch":34}', 'client wait_chunks {"timeout_ms":60000}']
    for index, (kind, row) in enumerate(cases.items()):
        name = f"subject{index}"
        target = f"@e[tag={name},limit=1]"
        identity = f'data:{{moddedmc:{{mob:"{kind}"}}}}'
        lines.extend([
            f"# {kind}",
            "cmd clear TestClient",
            f'cmd summon {row["carrier"]} 0.5 150 0.5 {{NoAI:1b,PersistenceRequired:1b,Tags:["{name}"],{identity}}}',
            f'cmd item replace entity TestClient hotbar.0 with {row["reject"]} 2',
            'client-step 12 wait_ticks {"ticks":12}', 'client hotbar_select {"slot":0}',
            'client look_at {"pos":[0.5,150.1,0.5]}', "live 15000",
            'client assert_pick {"expected":{"type":"entity"}}', 'client use {"ticks":1}',
            'client wait_ticks {"ticks":14}', f'cmd clear TestClient {row["reject"]} 0', "expect Found 2 matching",
            f"cmd data get entity {target} InLove", "expect following entity data: 0$",
            f'cmd item replace entity TestClient hotbar.0 with {row["feed"]} 2',
            'client wait_ticks {"ticks":10}', 'client assert_pick {"expected":{"type":"entity"}}',
        ])
        if row.get("tamed_only") or row.get("tames_first"):
            lines.extend([
                'client use {"ticks":1}', 'client wait_ticks {"ticks":14}',
                f"cmd data get entity {target} InLove", "expect following entity data: 0$",
                *([f'cmd clear TestClient {row["feed"]} 0', "expect Found 1 matching"] if row.get("tames_first") else []),
                f'cmd data merge entity {target} {{{owner_field(row["carrier"])}:[I;1,2,3,4]}}',
                f'cmd item replace entity TestClient hotbar.0 with {row["feed"]} 2',
                'client wait_ticks {"ticks":10}', 'client assert_pick {"expected":{"type":"entity"}}',
            ])
        lines.extend([
            'client use {"ticks":1}', 'client wait_ticks {"ticks":14}',
            f'cmd clear TestClient {row["feed"]} 0', "expect Found 1 matching",
            f"cmd data get entity {target} InLove", "expect following entity data: [1-6][0-9][0-9]$",
            "freeze", f'client screenshot {{"name":"{name}-fed","hide_hud":true}}',
        ])
        if treat := row.get("treat"):
            lines.extend([
                f"cmd data merge entity {target} {{InLove:0}}",
                f"cmd item replace entity TestClient hotbar.0 with {treat} 2",
                'client-step 12 wait_ticks {"ticks":12}', "live 15000",
                'client assert_pick {"expected":{"type":"entity"}}', 'client use {"ticks":1}',
                'client wait_ticks {"ticks":14}', f'cmd clear TestClient {treat} 0', "expect Found 1 matching",
                f"cmd data get entity {target} InLove", "expect following entity data: 0$", "freeze",
            ])
        lines.extend([
            f"cmd tp {target} 5.5 150 5.5", f"cmd kill {target}",
        ])
    lines.extend(["client assert_no_render_errors", "client disconnect", "stop"])
    return ("\n".join(lines) + "\n").encode()


def scenario(package, cases):
    if not cases or not re.fullmatch("[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("expected a package and at least one feeding check")
    lines = [f"mods target/mods/{package}.mmc", "start", "cmd gamerule minecraft:spawn_mobs false",
             "botstart keeper", r"await 25 \[bot\] joined as keeper", "bot physics manual",
             "cmd gamemode creative keeper", "cmd tp keeper 1028.5 185 1026.5",
             r"await 15 \[bot\] teleported to .*1028\.5.*185\.0.*1026\.5",
             "cmd forceload add 1028 1028", "await-cmd 20 ^Test passed && execute if loaded 1028 184 1028",
             "cmd fill 1024 184 1024 1039 184 1039 minecraft:stone",
             "cmd fill 1024 185 1024 1039 199 1039 minecraft:air",
             "cmd gamemode survival keeper", "bot hotbar 0"]
    for index, (kind, row) in enumerate(cases.items()):
        tag, carrier, food, wrong = (row[k] for k in ("tag", "carrier", "feed", "reject"))
        name = f"subject{index}"
        identity = f'data:{{moddedmc:{{mob:"{kind}"}}}}'
        entity = f"@e[tag={name},limit=1]"
        use = f"bot interact {carrier.removeprefix('minecraft:')} 1028.5 185 1029.5 main"
        lines.extend([
            f"# {kind} rejects {wrong} and enters love mode on {food}.",
            "cmd clear keeper",
            f'cmd summon {carrier} 1028.5 185 1029.5 '
            f'{{PersistenceRequired:1b,NoAI:1b,Tags:["{name}"],{identity}}}',
            f"await-cmd 6 ^Test passed && execute if entity @e[tag={name},type={carrier},nbt={{{identity}}}]",
            f"bot expect entity-within 6 {carrier} near 1028.5 185 1029.5 within 0.2 count 1",
            r"await 8 \[bot\] did: expect entity-within",
            f"cmd item replace entity keeper hotbar.0 with {wrong} 2",
            f"await-cmd 5 Found 2 matching item && clear keeper {wrong} 0",
            *([f"await-cmd 5 No items were found && clear keeper #{tag} 0"] if tag else []),
            use, rf"await 5 \[bot\] did: interact {carrier.split(':')[1]} ", "wait 0.35",
            f"await-cmd 5 Found 2 matching item && clear keeper {wrong} 0",
            f"await-cmd 5 following entity data: 0$ && data get entity {entity} InLove",
            f"cmd item replace entity keeper hotbar.0 with {food} 2",
            f"await-cmd 5 Found 2 matching item && clear keeper {'#' + tag if tag else food} 0",
        ])
        if row.get("tamed_only") or row.get("tames_first"):
            field = owner_field(carrier)
            lines.extend([
                use, rf"await 5 \[bot\] did: interact {carrier.split(':')[1]} ", "wait 0.35",
                f"await-cmd 5 following entity data: 0$ && data get entity {entity} InLove",
                *([f"await-cmd 5 Found 1 matching item && clear keeper {food} 0"] if row.get("tames_first") else []),
                f"cmd data merge entity {entity} {{{field}:[I;1,2,3,4]}}",
                f"await-cmd 5 following entity data: 4$ && data get entity {entity} {field}[3]",
                f"cmd item replace entity keeper hotbar.0 with {food} 2",
                f"await-cmd 5 Found 2 matching item && clear keeper {food} 0",
            ])
        lines.extend([
            use,
            f"await-cmd 5 following entity data: [1-6][0-9][0-9]$ && data get entity {entity} InLove",
            f"await-cmd 5 Found 1 matching item && clear keeper {food} 0",
        ])
        if treat := row.get("treat"):
            lines.extend([
                f"cmd data merge entity {entity} {{InLove:0}}",
                f"cmd item replace entity keeper hotbar.0 with {treat} 2",
                f"await-cmd 5 Found 2 matching item && clear keeper {treat} 0",
                use, f"await-cmd 5 Found 1 matching item && clear keeper {treat} 0",
                f"await-cmd 5 following entity data: 0$ && data get entity {entity} InLove",
            ])
        lines.extend([
            f"cmd tp {entity} 1036.5 185 1036.5",
            f"cmd kill {entity}",
            f"await-cmd 5 ^Test passed && execute unless entity @e[tag={name}]",
        ])
    lines.extend([r"reject (?i)panicked|trapped|failed to register|\[bot\] error", "bot quit", "stop"])
    return ("\n".join(lines) + "\n").encode()
