"""Generate recipe advancements with plain inventory triggers and live pickup checks."""

from collections import defaultdict

import port_crafting
from port_jar import CONDITIONS, REGISTRY_RENAMES


def reward(value):
    rewards = value.get("rewards")
    if not isinstance(rewards, dict) or rewards.keys() != {"recipes"}:
        raise ValueError("review advancement rewards")
    recipes = rewards["recipes"]
    if not isinstance(recipes, list) or len(recipes) != 1:
        raise ValueError("expected a single recipe reward")
    return port_crafting.item(recipes[0])


def inventory(rule):
    if not isinstance(rule, dict):
        raise ValueError("review inventory predicate")
    if rule.keys() == {"tag"}:
        return "#" + port_crafting.item(rule["tag"])
    if rule.keys() != {"items"}:
        raise ValueError("review inventory predicate fields")
    values = rule["items"]
    if isinstance(values, str) and values.startswith("#"):
        return "#" + port_crafting.item(values[1:])
    choices = values if isinstance(values, list) else [values]
    if not 1 <= len(choices) <= 128:
        raise ValueError("invalid inventory item list")
    names = [REGISTRY_RENAMES.get(port_crafting.item(key), key) for key in choices]
    return names if isinstance(values, list) else names[0]


def normalize(value, recipe):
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
    if (not isinstance(required, list) or len(required) != 1 or not isinstance(required[0], list)
            or not all(isinstance(k, str) for k in required[0]) or len(required[0]) != len(criteria)
            or set(required[0]) != criteria.keys()):
        raise ValueError("review combined advancement requirements")
    result, inputs = {}, []
    for key, rule in criteria.items():
        if not isinstance(rule, dict) or rule.keys() - {"trigger", "conditions"}:
            raise ValueError("invalid advancement criterion")
        conditions = rule.get("conditions", {})
        if not isinstance(conditions, dict):
            raise ValueError("invalid advancement predicate")
        trigger = rule.get("trigger")
        if trigger == "minecraft:recipe_unlocked":
            if conditions not in ({"recipe": recipe}, {"recipes": recipe}, {"recipes": [recipe]}):
                raise ValueError("review alternate recipe trigger")
        elif trigger == "minecraft:inventory_changed":
            items = conditions.get("items")
            if conditions.keys() != {"items"} or not isinstance(items, list) or len(items) != 1:
                raise ValueError("review multi-stack or slot predicate")
            choices = inventory(items[0])
            inputs.append(choices)
            rule = dict(rule, conditions={"items": [{"items": choices}]})
        else:
            raise ValueError(f"review advancement trigger {trigger!r}")
        result[key] = rule
    if not inputs:
        raise ValueError("no inventory trigger")
    return dict(value, criteria=result), inputs


def recipe_unlock(path, value):
    return (path.split("/")[1] == "advancement" and isinstance(value, dict)
            and isinstance(value.get("rewards"), dict) and "recipes" in value["rewards"])


def target(path, value):
    # The host currently ignores the entire minecraft namespace when registering
    # dynamic advancements. An existing vanilla criterion could mask this.
    if path.startswith("minecraft/"):
        raise ValueError("host ignores minecraft advancement overrides")
    return normalize(value, reward(value))[0]


def example(path, value, tags, validate=None):
    if len(path) > 256:
        raise ValueError("advancement ID exceeds scenario limit")
    recipe = reward(value)
    _, inputs = normalize(value, recipe)
    witness = port_crafting.ingredient(inputs[0], tags)
    if validate:
        for entries in inputs:
            for key in entries if isinstance(entries, list) else [entries]:
                validate(key)
        validate(witness)
    advancement = port_crafting.item(path[:-5].replace("/advancement/", ":", 1))
    return dict(path=path, advancement=advancement, recipe=recipe, item=witness)


def collect(port, release, dependencies, resources, review, validate, conditions):
    tags = None
    cases = []
    for path, (value, raw) in sorted(release.data.items()):
        if not recipe_unlock(path, value):
            continue
        try:
            if path in release.issues:
                raise ValueError(release.issues[path])
            recipe = reward(value)
            target = recipe.replace(":", "/recipe/", 1) + ".json"
            if target not in resources:
                raise ValueError("recipe outside verified selection")
            if target in conditions:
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
        groups[case["item"]].append(case)
    lines = ["cmd gamemode survival crafter", "cmd fill 3 151 1 5 151 3 minecraft:stone",
             "cmd clear crafter", *assertions(cases, "false")]
    items = list(groups)
    for index in range(0, len(items), 16):
        batch = items[index:index + 16]
        for item in batch:
            lines.append('cmd summon minecraft:item 4.5 152 2.5 {Item:{id:"' + item +
                         '",count:1},PickupDelay:0s,Motion:[0.0d,0.0d,0.0d]}')
        lines.extend(assertions([case for key in batch for case in groups[key]], "true"))
        lines.append("cmd clear crafter")
    lines.append("cmd fill 3 151 1 5 151 3 minecraft:air")
    return "\n".join(lines) + "\n"
