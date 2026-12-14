"""Generate recipe advancements with plain inventory triggers and live pickup checks."""

from collections import defaultdict

import port_crafting
from port_jar import CONDITIONS, REGISTRY_RENAMES


def rewards(value):
    rewards = value.get("rewards")
    if not isinstance(rewards, dict) or rewards.keys() != {"recipes"}:
        raise ValueError("review advancement rewards")
    recipes = rewards["recipes"]
    if not isinstance(recipes, list) or not 1 <= len(recipes) <= 256:
        raise ValueError("expected 1 to 256 recipe rewards")
    names = [port_crafting.item(key) for key in recipes]
    if len(set(names)) != len(names):
        raise ValueError("duplicate recipe reward")
    return names


def reward_paths(value):
    return [name.replace(":", "/recipe/", 1) + ".json" for name in rewards(value)]


def vanilla(key):
    if isinstance(key, str) and ":" not in key:
        key = "minecraft:" + key
    return port_crafting.item(key)


def inventory(rule):
    if not isinstance(rule, dict):
        raise ValueError("review inventory predicate")
    if rule.keys() == {"tag"}:
        return "#" + vanilla(rule["tag"])
    if rule.keys() != {"items"}:
        raise ValueError("review inventory predicate fields")
    values = rule["items"]
    if isinstance(values, str) and values.startswith("#"):
        return "#" + vanilla(values[1:])
    choices = values if isinstance(values, list) else [values]
    if not 1 <= len(choices) <= 128:
        raise ValueError("invalid inventory item list")
    names = [REGISTRY_RENAMES.get(key, key) for key in map(vanilla, choices)]
    return names if isinstance(values, list) else names[0]


def normalize(value, recipes):
    if value.keys() & CONDITIONS:
        raise ValueError("loader conditions")
    if (value.keys() - {"parent", "criteria", "requirements", "rewards", "sends_telemetry_event"}
            or value.get("parent", "minecraft:recipes/root") != "minecraft:recipes/root"
            or value.get("sends_telemetry_event", False) is not False):
        raise ValueError("review advancement parent, display or custom fields")
    criteria = value.get("criteria")
    if not isinstance(criteria, dict) or not 1 <= len(criteria) <= 128:
        raise ValueError("invalid advancement criteria")
    required = value.get("requirements", [[key] for key in criteria])
    if (not isinstance(required, list) or not 1 <= len(required) <= len(criteria)
            or any(not isinstance(group, list) or not 1 <= len(group) <= len(criteria) for group in required)):
        raise ValueError("invalid advancement requirements")
    names = [key for group in required for key in group]
    if (len(names) != len(criteria) or not all(isinstance(k, str) and k for k in names)
            or set(names) != criteria.keys()):
        raise ValueError("review missing or repeated advancement criteria")
    result, inputs = {}, {}
    for key, rule in criteria.items():
        if not isinstance(rule, dict) or rule.keys() - {"trigger", "conditions"}:
            raise ValueError("invalid advancement criterion")
        conditions = rule.get("conditions", {})
        if not isinstance(conditions, dict):
            raise ValueError("invalid advancement predicate")
        trigger = vanilla(rule.get("trigger"))
        rule = dict(rule, trigger=trigger)
        if trigger == "minecraft:recipe_unlocked":
            keys = conditions.get("recipes", conditions.get("recipe"))
            single = (conditions.keys() in ({"recipe"}, {"recipes"})
                      and isinstance(keys, str) and keys in recipes)
            if not single and conditions != {"recipes": recipes}:
                raise ValueError("review alternate recipe trigger")
        elif trigger == "minecraft:inventory_changed":
            items = conditions.get("items")
            if conditions.keys() != {"items"} or not isinstance(items, list) or not 1 <= len(items) <= 36:
                raise ValueError("review inventory size or slot predicate")
            inputs[key] = [inventory(entry) for entry in items]
            rule["conditions"] = {"items": [{"items": choices} for choices in inputs[key]]}
        else:
            raise ValueError(f"review advancement trigger {trigger!r}")
        result[key] = rule
    # A group is OR. Every group must be reachable before the player knows a recipe.
    groups = [[inputs[key] for key in group if key in inputs] for group in required]
    if not all(groups):
        raise ValueError("no inventory trigger for required group")
    return dict(value, criteria=result), groups


def recipe_unlock(path, value):
    return (path.split("/")[1] == "advancement" and isinstance(value, dict)
            and isinstance(value.get("rewards"), dict) and "recipes" in value["rewards"])


def target(path, value):
    # The host currently ignores the entire minecraft namespace when registering
    # dynamic advancements. An existing vanilla criterion could mask this.
    if path.startswith("minecraft/"):
        raise ValueError("host ignores minecraft advancement overrides")
    return normalize(value, rewards(value))[0]


def pickup_items(group, tags, validate):
    if validate:
        for predicates in group:
            for choices in predicates:
                for key in choices if isinstance(choices, list) else [choices]:
                    validate(key)
    reason = "missing inventory trigger"
    for predicates in group:
        try:
            items = [port_crafting.ingredient(entry, tags) for entry in predicates]
            if validate:
                for key in items:
                    validate(key)
            return items
        except ValueError as error:
            reason = str(error)
    raise ValueError(reason)


def example(path, value, tags, validate=None):
    if len(path) > 256:
        raise ValueError("advancement ID exceeds scenario limit")
    recipes = rewards(value)
    _, groups = normalize(value, recipes)
    items = dict.fromkeys(key for group in groups for key in pickup_items(group, tags, validate))
    if len(items) > 36:
        raise ValueError("pickup exceeds player inventory")
    advancement = port_crafting.item(path[:-5].replace("/advancement/", ":", 1))
    return dict(path=path, advancement=advancement, recipes=recipes, items=list(items))


def collect(port, release, dependencies, resources, review, validate, conditions):
    tags = None
    cases = []
    for path, (value, raw) in sorted(release.data.items()):
        if not recipe_unlock(path, value):
            continue
        try:
            if path in release.issues:
                raise ValueError(release.issues[path])
            paths = reward_paths(value)
            if any(p not in resources for p in paths):
                raise ValueError("recipe outside verified selection")
            if any(p in conditions for p in paths):
                raise ValueError("conditional recipe reward")
            if len(cases) >= 4096:
                raise ValueError("advancement scenario limit")
            if tags is None:
                tags = port_crafting.tag_examples(port, dependencies=dependencies.values())
            cases.append(example(path, value, tags, validate))
            resources[path] = raw
        except ValueError as error:
            review.append(dict(path=path, kind="advancement/recipes", reason=str(error)[:512]))
    return cases


def assertions(cases, done):
    for index in range(0, len(cases), 12):
        required = ",".join(c["advancement"] + "=" + done for c in cases[index:index + 12])
        yield "await-cmd 15 ^Test passed && execute if entity @a[name=crafter,advancements={" + required + "}]"


def steps(cases):
    # Use a fresh player's empty inventory, before any workstation or food tests.
    groups = defaultdict(list)
    for case in cases:
        groups[tuple(case["items"])].append(case)
    lines = ["cmd gamemode survival crafter", "cmd fill 3 151 1 5 151 3 minecraft:stone",
             "cmd clear crafter", *assertions(cases, "false")]

    def pickup(items, checks):
        for item in items:
            lines.append('cmd summon minecraft:item 4.5 152 2.5 {Item:{id:"' + item +
                         '",count:1},PickupDelay:0s,Motion:[0.0d,0.0d,0.0d]}')
        lines.extend(assertions(checks, "true"))
        lines.append("cmd clear crafter")

    # Keep all predicates for the same inventory event in one inventory.
    items = []
    for keys, checks in groups.items():
        if len(keys) > 1:
            pickup(keys, checks)
        else:
            items.append(keys[0])
    for index in range(0, len(items), 16):
        batch = items[index:index + 16]
        pickup(batch, [case for key in batch for case in groups[(key,)]])
    lines.append("cmd fill 3 151 1 5 151 3 minecraft:air")
    return "\n".join(lines) + "\n"
