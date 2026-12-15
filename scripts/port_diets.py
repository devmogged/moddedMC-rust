"""Read food tests, temptation ingredients and simple dropped-item callbacks."""

import hashlib
import json
import re
from collections import Counter, defaultdict

import port_food_predicates
import port_taming
import port_tempt
from port_jar import changed_files, decode, tag_member, write_files
from port_spawns import resource
from port_tempt import INGREDIENT_TYPE, TAG, tag_fields

STACK = "net/minecraft/world/item/ItemStack"
KEY = "Lnet/minecraft/resources/ResourceKey;"
LOCATION = "net/minecraft/resources/ResourceLocation"
HELPER = "(Ljava/lang/String;)" + TAG
PAIR = "(Ljava/lang/String;Ljava/lang/String;)"
TEMPT = "net/minecraft/world/entity/ai/goal/TemptGoal"


def namespace(body):
    """Only the item registry. Block, biome and entity tags have the same erased type."""
    if (len(body) not in (6, 8)
            or body[0] not in {("GETSTATIC", "net/minecraft/core/registries/Registries", field, KEY)
                              for field in ("ITEM", "f_256913_")}
            or body[-2] not in {("INVOKESTATIC", TAG[1:-1], name, f"({KEY}L{LOCATION};){TAG}")
                                for name in ("create", "m_203882_")}
            or body[-1] != ("ARETURN",)):
        return None
    identifier = body[1:-2]
    if identifier[:2] == [("NEW", LOCATION), ("DUP",)]:
        if identifier[-1] != ("INVOKESPECIAL", LOCATION, "<init>", PAIR + "V"):
            return None
        identifier = identifier[2:]
    elif identifier[-1] != ("INVOKESTATIC", LOCATION, "fromNamespaceAndPath", PAIR + f"L{LOCATION};"):
        return None
    if len(identifier) == 3 and identifier[0][0] == "STRING" and identifier[1] == ("ALOAD_0",):
        return identifier[0][1]


def aliases(methods):
    writes = Counter()
    result = {}
    for (owner, name, _), body in methods.items():
        if name != "<clinit>":
            continue
        start = 0
        for i, op in enumerate(body):
            if op[0] != "PUTSTATIC":
                continue
            first, start = start, i + 1
            field = op[1:]
            if field[-1] == INGREDIENT_TYPE:
                writes[field] += 1
                if field[0] == owner and (owner, "<ingredient>", field[1]) in methods:
                    found = tag_fields(body[first:i])
                    if found and all(ref[-1] == TAG for ref in found):
                        result[field] = found
                continue
            if field[-1] != TAG:
                continue
            writes[field] += 1
            if (i < 2 or field[0] != owner or (owner, "<tag>", field[1]) not in methods
                    or body[i-2][0] != "STRING" or body[i-1][0] != "INVOKESTATIC" or body[i-1][3] != HELPER):
                continue
            helper = body[i-1][1:]
            code = methods.get(helper, [])
            ns = namespace(code)
            tag = f"{ns}:{body[i-2][1]}"
            if ns and resource(tag):
                result[field] = dict(tag=tag, field=field, helper=helper, helper_digest=digest(code))
    return {field: row for field, row in result.items() if writes[field] == 1}


def digest(code):
    return hashlib.sha256(json.dumps(code, separators=(",", ":")).encode()).hexdigest()


def dependencies(release, tags):
    """Track this release's nested contributions, including missing providers, without expanding membership."""
    pending = set(tags)
    sources = {}
    while pending:
        tag = pending.pop()
        if tag in sources:
            continue
        if len(sources) == 256:
            raise ValueError("too many nested item tags")
        ns, key = tag.split(":")
        path = f"{ns}/tags/item/{key}.json"
        sources[tag] = release.hashes.get(("data", path))
        if reason := release.issues.get(path):
            raise ValueError(f"{path}: {reason}")
        if path in release.data:
            data = release.data[path][0]
            if not isinstance(data, dict) or not isinstance(data.get("values"), list):
                raise ValueError(f"invalid item tag {path}")
            for entry in data["values"]:
                member, _ = tag_member(entry)
                if member.startswith("#"):
                    pending.add(member[1:])
    return dict(sorted(sources.items()))


def resolve(row, fields, bindings, release):
    if len(fields) == 1 and fields[0][-1] == INGREDIENT_TYPE:
        row["ingredient"] = fields[0]
        fields = bindings.get(fields[0])
        if not fields:
            row["review"] = "unresolved or mutable ingredient field"
            return
    row["fields"] = fields
    for field in fields:
        if field not in bindings:
            row["review"] = f"no unique static final item tag for {field[0]}.{field[1]}"
            return
    row["bindings"] = [bindings[field] for field in fields]
    row["tags"] = [binding["tag"] for binding in row["bindings"]]
    try:
        row["resources"] = dependencies(release, row["tags"])
    except ValueError as error:
        row["review"] = str(error)


def analyze(release, methods, classes, entities):
    bindings = aliases(methods)
    holders = port_tempt.aliases(methods)
    parents = {owner: desc for owner, name, desc in methods if name == "<parent>"}
    owners = defaultdict(dict)
    for key, code in methods.items():
        owner, name, desc = key
        if (name in ("mobInteract", "m_6071_") and desc == port_taming.INTERACT
                and any(len(op) == 4 and op[2] in ("tame", "m_21828_") for op in code)):
            if "taming" in owners[owner]:
                owners[owner]["taming"]["review"] = "ambiguous taming actions"
                continue
            row = owners[owner]["taming"] = dict(method=key, digest=digest(code))
            if result := port_taming.roll(key, code, holders, parents, methods):
                row.update(result)
                if override := row.get("consume_override"):
                    row["consume_digest"] = digest(methods[override])
            else:
                row["review"] = "custom taming action"
        if name in ("isFood", "m_6898_", "canTargetItem") and desc == f"(L{STACK};)Z":
            role = "pickup" if name == "canTargetItem" else "food"
            if role in owners[owner]:
                owners[owner][role]["review"] = f"ambiguous {role} methods"
                continue
            row = owners[owner][role] = dict(method=key, digest=digest(code))
            if role == "food":
                if result := port_food_predicates.predicate(code, owner, holders, parents, methods):
                    row.update(result)
                    if "items" not in result:
                        resolve(row, result["fields"], bindings, release)
                else:
                    row["review"] = "conditional or custom food test"
            elif (len(code) == 4 and code[0] == ("ALOAD_1",) and code[1][0] == "GETSTATIC"
                    and code[1][3] == TAG and code[3] == ("IRETURN",)
                    and code[2] in {("INVOKEVIRTUAL", STACK, n, f"({TAG})Z") for n in ("is", "m_204117_")}):
                resolve(row, [code[1][1:]], bindings, release)
            else:
                row["review"] = f"conditional or custom {role} test"
        if name == "onGetItem" and desc == "(Lnet/minecraft/world/entity/item/ItemEntity;)V":
            row = owners[owner]["pickup_heal"] = dict(method=key, digest=digest(code))
            if (len(code) == 4 and code[0] == ("ALOAD_0",) and code[1][0] == "FLOAT"
                    and code[2] in {("INVOKEVIRTUAL", owner, n, "(F)V") for n in ("heal", "m_5634_")}
                    and code[3] == ("RETURN",) and float(code[1][1]) > 0):
                row.update(amount=float(code[1][1]), call=code[2][1:])
            else:
                row["review"] = "conditional or custom pickup action"
        if name in ("registerGoals", "m_8099_") and desc == "()V":
            goals = [(i, goal) for i, goal in enumerate(classes.get(owner, [])) if goal.get("constructor") == TEMPT]
            if not goals and code != [("CONTROL_FLOW",)]:
                continue
            row = owners[owner]["tempt"] = dict(method=key, digest=digest(code))
            if not goals:
                row["review"] = "conditional or exceptional goal registration"
            elif len(goals) != 1:
                row["review"] = "multiple temptation goals"
            elif spec := goals[0][1].get("tag_goal"):
                index, goal = goals[0]
                row.update(index=index, priority=goal["priority"], speed=spec["speed"], can_scare=spec["can_scare"])
                resolve(row, spec["fields"], bindings, release)
            else:
                row["review"] = goals[0][1].get("review", "literal items handled by --goals")

    species, suggestions = {}, {}
    bound = set()
    for kind, entity in sorted(entities.items()):
        owner = entity["class"]
        if owner not in owners:
            continue
        bound.add(owner)
        species[kind] = {"class": owner, **owners[owner]}
        roles = sorted(role for role, row in owners[owner].items() if "review" not in row)
        if roles:
            suggestions[kind] = {"class": owner, "use": roles}
    unbound = {owner: owners[owner] for owner in sorted(owners.keys() - bound)}
    names = set(owners)
    for details in owners.values():
        for row in details.values():
            names.update(field[0] for field in row.get("fields", []))
            if "ingredient" in row:
                names.add(row["ingredient"][0])
            names.update(binding["helper"][0] for binding in row.get("bindings", []))
    sources = {name: release.hashes.get(("class", name + ".class")) for name in sorted(names)}
    return dict(species=species, suggestions=suggestions, unbound=unbound, sources=sources)


def changes(before, after):
    old, new = before["species"], after["species"]
    # Interaction and taming guards can change without altering the food predicate.
    return sorted(key for key in old.keys() | new.keys()
                  if old.get(key) != new.get(key) or
                  before["sources"].get(old[key]["class"]) != after["sources"].get(new[key]["class"]))


def symbol(kind):
    return re.sub("[^A-Z0-9_]", "_", kind.split(":")[1].upper())


def select(report, policy):
    if not isinstance(policy, dict) or not policy:
        raise ValueError("expected a nonempty map of species to diet selections")
    chosen, symbols = {}, set()
    for kind, rule in sorted(policy.items()):
        if (not resource(kind) or not isinstance(rule, dict) or rule.keys() != {"class", "use"}
                or not isinstance(rule["use"], list) or not rule["use"]
                or any(role not in ("food", "pickup", "pickup_heal", "tempt", "taming") for role in rule["use"])
                or len(set(rule["use"])) != len(rule["use"])):
            raise ValueError(f"invalid diet selection for {kind}")
        owner = report["species"].get(kind)
        if not owner or owner["class"] != rule["class"]:
            raise ValueError(f"{kind}: missing or changed entity factory")
        stem = symbol(kind)
        if stem in symbols or stem[0].isdigit():
            raise ValueError(f"{kind}: ambiguous or invalid Rust name")
        symbols.add(stem)
        chosen[kind] = {}
        for role in sorted(rule["use"]):
            row = owner.get(role, {"review": "missing method"})
            if "review" in row:
                raise ValueError(f"{kind} {role}: {row['review']}")
            chosen[kind][role] = row
    return chosen


def module(chosen):
    lines = ["// Generated by scripts/port_native.py --diets. Resolve item tags against the live registry."]
    rolls = {kind: row["taming"] for kind, row in chosen.items() if "taming" in row}
    if rolls:
        lines.extend(["", "#[rustfmt::skip]",
                      "pub(crate) fn taming_bound(kind: &str, item: &str) -> Option<i32> {",
                      "    match (kind, item) {"])
        for kind, row in rolls.items():
            lines.append(f'        ("{kind}", "{row["item"]}") => Some({row["bound"]}),')
        lines.extend(["        _ => None,", "    }", "}"])
    tests = {kind: row["food"] for kind, row in chosen.items() if "food" in row
             and ("items" in row["food"] or row["food"].get("tamed_only"))}
    if tests:
        tame = "tamed" if any(rule.get("tamed_only") for rule in tests.values()) else "_tamed"
        lines.extend(["", "#[rustfmt::skip]",
                      f"pub(crate) fn matches_food(kind: &str, item: &str, {tame}: bool) -> bool {{",
                      "    match kind {"])
        for kind, rule in tests.items():
            if items := rule.get("items"):
                values = " | ".join(json.dumps(key) for key in items)
                test = f"matches!(item, {values})" if len(items) > 1 else f"item == {values}"
            else:
                tag, = rule["tags"]
                test = f'moddedmc_api::tags::require().is_ok_and(|tags| tags.contains("item", "{tag}", item))'
            condition = "tamed && " if rule.get("tamed_only") else ""
            lines.append(f'        "{kind}" => {condition}{test},')
        lines.extend(["        _ => false,", "    }", "}"])
    for role in ("food", "pickup"):
        tags = {kind: row[role]["tags"][0] for kind, row in chosen.items()
                if role in row and (role != "food" or kind not in tests)}
        if not tags:
            continue
        lines.extend(["", "#[rustfmt::skip]", f"pub(super) mod {role} {{"])
        lines.extend(f'    pub(crate) const {symbol(kind)}: &str = "{tag}";' for kind, tag in tags.items())
        if role == "food":
            lines.extend(["", "    pub(crate) fn for_kind(kind: &str) -> Option<&'static str> {", "        match kind {"])
            lines.extend(f'            "{kind}" => Some({symbol(kind)}),' for kind in tags)
            lines.extend(["            _ => None,", "        }", "    }"])
        lines.append("}")
    heals = {kind: row["pickup_heal"]["amount"] for kind, row in chosen.items() if "pickup_heal" in row}
    if heals:
        lines.extend(["", "#[rustfmt::skip]", "pub(super) mod pickup_heal {"])
        lines.extend(f'    pub(crate) const {symbol(kind)}: f32 = {amount};' for kind, amount in heals.items())
        lines.append("}")
    tempt = {kind: row["tempt"] for kind, row in chosen.items() if "tempt" in row}
    if tempt:
        lines.extend([
            "", "pub(super) struct Tempt {", "    pub(super) priority: u32,", "    pub(super) speed: f64,",
            "    pub(super) can_scare: bool,", "    pub(super) tags: &'static [&'static str],", "}",
            "", "#[rustfmt::skip]", "impl Tempt {",
        ])
        for kind, spec in tempt.items():
            lines.append(f'    pub(super) const {symbol(kind)}: Self = Self {{ priority: {spec["priority"]}, '
                         f'speed: {spec["speed"]}, can_scare: {str(spec["can_scare"]).lower()}, '
                         f'tags: &{json.dumps(spec["tags"])} }};')
        lines.extend(["", "    pub(super) fn for_kind(kind: &str) -> Option<&'static Self> {", "        match kind {"])
        lines.extend(f'            "{kind}" => Some(&Self::{symbol(kind)}),' for kind in tempt)
        lines.extend(["            _ => None,", "        }", "    }", "}"])
    return ("\n".join(lines) + "\n").encode()


def run(args):
    import port_goals
    inputs = [{"jar": str(path)} for path in (args.jar, args.against) if path]
    result, *baseline = port_goals.batch(inputs, with_sounds=True)["releases"]
    report = result["diets"]
    if baseline:
        report["changed"] = changes(baseline[0]["diets"], report)
    policy = {} if args.diets is True else decode(args.diets.read_bytes(), args.diets)[0]
    chosen = {} if args.diets is True else select(report, policy)
    if args.json:
        print(json.dumps(dict(report, sha256=result["sha256"], selected=chosen), indent=2, sort_keys=True))
    else:
        roles = Counter(role for row in report["suggestions"].values() for role in row["use"])
        print(f"{roles['food']} food tests, {roles['pickup']} dropped-item tests, "
              f"{roles['pickup_heal']} pickup heals, {roles['tempt']} temptation goals, "
              f"{roles['taming']} taming rolls. "
              f"{len(report['unbound'])} classes without a verified entity factory.")
        print(f"{len(chosen)} species selected. Review callback order and item use before wiring the module.")
    destination = args.scenario or args.client_scenario
    if not (args.write or args.check or destination):
        return 0
    if not chosen or not (args.port / "Cargo.toml").is_file():
        raise ValueError("provide a reviewed diet policy and an existing Rust port with Cargo.toml")
    path = args.port / "src/release_diets.rs"
    outputs, previous = {}, {}
    if args.write or args.check:
        outputs[path] = module(chosen)
    if baseline:
        previous_rules = args.against_diets
        prior = decode(previous_rules.read_bytes(), previous_rules)[0] if previous_rules else policy
        previous[path] = module(select(baseline[0]["diets"], prior))
    if destination:
        import port_diet_checks
        import port_probe
        if destination.exists() or destination.suffix != ".txt":
            raise ValueError("choose a new .txt feeding scenario")
        cases = port_diet_checks.load(args.port, result, chosen)
        if args.select:
            matched = set()
            cases = port_diet_checks.filter_cases(cases, args.select, matched)
            if missing := set(args.select) - matched:
                raise ValueError(f"no reviewed feeding check matched {min(missing)!r}")
        outputs[destination] = (port_diet_checks.client_scenario(cases) if args.client_scenario
                                else port_diet_checks.scenario(port_probe.package_name(args.port), cases))
    pending = changed_files(outputs, previous, not args.check)
    if args.check:
        return int(bool(pending))
    write_files(pending)
    return 0
