"""Exercise single-input Create recipes without assuming a particular random sequence."""

import json
from collections import Counter, defaultdict
from functools import cache
from pathlib import Path

from port_basin import convert_result, sample_size
from port_crafting import ingredient, item

GRIND_TYPES = {"create:milling", "create:crushing"}
FAN_TYPES = {"create:haunting", "create:splashing"}


@cache
def stack_limits():
    path = Path(__file__).resolve().parents[1] / "engine/pumpkin/assets/items.json"
    if not path.is_file():
        return {}
    items = json.loads(path.read_bytes())
    return {"minecraft:" + key: value["components"]["minecraft:max_stack_size"] for key, value in items.items()}


def normalize(value):
    if (not isinstance(value, dict) or not isinstance(value.get("type"), str)
            or value["type"] not in GRIND_TYPES | FAN_TYPES):
        raise ValueError("expected a single-input Create recipe")
    fields = value.copy()
    if "processingTime" in fields:
        if "processing_time" in fields:
            raise ValueError("ambiguous processing time")
        fields["processing_time"] = fields.pop("processingTime")
    # ProcessingRecipeParams defaults to zero. Wheels apply a recipe below
    # 20 ticks, but a millstone only finishes a running (positive) timer.
    minimum = 0 if fields["type"] == "create:crushing" else 1
    ticks = fields.get("processing_time", 0)
    if fields["type"] in FAN_TYPES:
        if "processing_time" in fields:
            raise ValueError("unexpected fan processing time")
    elif type(ticks) is not int or not minimum <= ticks <= 2**31 - 1:
        raise ValueError("invalid processing time")
    inputs = [fields["ingredient"]] if "ingredient" in fields else fields.get("ingredients")
    if (fields.keys() - {"type", "processing_time", "results", "ingredient", "ingredients"}
            or "ingredients" in fields and "ingredient" in fields
            or not isinstance(inputs, list) or len(inputs) != 1):
        raise ValueError("expected a single ingredient with no extra fields")
    source = inputs[0]
    if isinstance(source, str):
        item(source.removeprefix("#"))
    elif isinstance(source, dict) and source.keys() in ({"item"}, {"tag"}):
        item(next(iter(source.values())))
    else:
        raise ValueError("unsupported processing ingredient")
    if not isinstance(fields.get("results"), list) or not fields["results"]:
        raise ValueError("expected processing results")
    products = [convert_result(v) for v in fields["results"]]
    if any("amount" in v or v.get("chance", 1) == 0 for v in products):
        raise ValueError("expected item results with nonzero chances")
    return dict(fields, results=products)


def roll_counts(amounts, stack):
    """Map each possible total to the result entries that must have rolled."""
    observed = {0: 0}
    for branch, amount in enumerate(amounts):
        totals = observed.copy()
        for base, flags in observed.items():
            for n in range(1, stack + 1):
                key = base + n * amount
                hits = flags | (1 << branch)
                if totals.setdefault(key, hits) != hits:
                    return None
        observed = totals
    return observed


def case_for(value, tags, *, fan):
    recipe = normalize(value)
    if fan != (recipe["type"] in FAN_TYPES):
        raise ValueError("expected a fan recipe" if fan else "expected a grinding recipe")
    ticks = recipe.get("processing_time", 0)
    if ticks > 1000:
        raise ValueError("long processing time")
    guaranteed, maximum = Counter(), Counter()
    bonuses = defaultdict(list)
    rolls = 1
    for result in recipe["results"]:
        key = result["id"]
        count, chance = result.get("count", 1), result.get("chance", 1)
        maximum[key] += count
        if chance == 1:
            guaranteed[key] += count
        else:
            bonuses[key].append(count)
            rolls = max(rolls, sample_size(chance))
    entry = recipe["ingredient"] if "ingredient" in recipe else recipe["ingredients"][0]
    source = ingredient(entry, tags, avoid=maximum.keys() if fan else ())
    if fan and (source in maximum or bonuses.keys() & guaranteed.keys()):
        raise ValueError("indistinguishable fan input or bonus")
    # A millstone stops when any output reaches 64. Leave room even if every roll hits.
    limits = stack_limits()
    capacity = min(limits.get(source, 64), *(limits.get(k, 64) // n for k, n in maximum.items()))
    repeated = {key: amounts for key, amounts in bonuses.items() if len(amounts) > 1}
    for amounts in repeated.values():
        # One- and four-item rolls can be distinguished in batches of up to
        # three inputs. Four single drops could masquerade as one bonus.
        if fan or roll_counts(amounts, 1) is None:
            raise ValueError("indistinguishable random results")
        while capacity > 1 and roll_counts(amounts, capacity) is None:
            capacity -= 1
    if len(maximum) > 9 or rolls > capacity * 256:
        raise ValueError("sample exceeds the machine budget")
    stacks = [min(rolls - n, capacity) for n in range(0, rolls, capacity)]
    products = [{"id": k, "min": guaranteed[k], "max": v} for k, v in maximum.items()]
    for product in products:
        if amounts := repeated.get(product["id"]):
            product["bonuses"] = amounts
    return dict(machine=recipe["type"], input=source, ticks=ticks,
                products=products, stacks=stacks)
