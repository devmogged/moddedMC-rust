"""Join explicitly reviewed creature rules to the releases in a native pack trial."""

import json
from dataclasses import dataclass, replace
from pathlib import Path

import port_egg_bindings
import port_entity_bindings
import port_goal_bindings
import port_goals
import port_jar
import port_mob_sounds
from port_spawns import resource


@dataclass
class Creatures:
    species: dict
    rules: dict
    goals: dict
    sounds: dict
    palette: bytes | None
    review: list

    def available(self, check_item, review):
        # Re-evaluate after every change in pack membership. Do not install a
        # partial temptation or replace a carrier's goals with an incomplete list.
        usable = {}
        for key, goals in self.goals.items():
            try:
                for goal in goals:
                    for item in goal["sdk"].get("tempt", ()):
                        check_item(item)
                usable[key] = goals
            except ValueError as error:
                review.append(dict(kind="goal", path=key, reason=f"{error} for {item}"))
        rules = dict(self.rules, goal={k: self.rules["goal"][k] for k in usable})
        return replace(self, rules=rules, goals=usable)

    def files(self, port):
        files = {port / port_egg_bindings.COLORS: self.palette} if self.palette else {}
        entities = dict(self.species)
        if self.rules.get("egg"):
            separate = {k: self.species[k] for k in self.rules["egg"]}
            for key in separate:
                entities[key] = {k: v for k, v in entities[key].items() if k != "egg"}
            files[port / "src/release_eggs.rs"] = port_egg_bindings.module(
                separate, entity_rules=self.rules["entity"])
        files[port / "src/release_entities.rs"] = port_entity_bindings.module(entities)
        for name, rules in self.rules.items():
            if name == "adapters":
                # The generated crate may contain only a subset of the original family.
                selected = [dict(spec, species=[kind]) for kind, group in sorted(rules.items())
                            if kind in self.goals for spec in group.values()]
                if selected:
                    files[port / port_goal_bindings.ADAPTERS] = (json.dumps(selected, indent=2) + "\n").encode()
                continue
            if rules:
                files[port / f"{name}-rules.json"] = (json.dumps(rules, indent=2) + "\n").encode()
        if self.goals:
            files[port / "src/release_goals.rs"] = port_goals.module(self.goals, self.rules["goal"])
        if self.sounds:
            files[port / "src/release_sounds.rs"] = port_mob_sounds.module(self.sounds, self.rules["sound"])
            files.update(port_mob_sounds.catalogs(port, self.sounds))
        return files


def arguments(parser):
    parser.add_argument("--creatures", type=Path, action="append", default=[], metavar="RULES",
                        help="reviewed entity rules or directory also containing goal and sound rules")


def read(path, value_type=dict):
    raw = port_jar.safe_path(path).read_bytes()
    rules = port_jar.decode(raw, path)[0]
    if (not isinstance(rules, dict) or not rules
            or any(not resource(k) or not isinstance(v, value_type) for k, v in rules.items())):
        raise ValueError(f"{path}: expected a nonempty map of species IDs to rules")
    return rules


def policies(paths):
    rules = dict(entity={}, goal={}, sound={}, egg={}, adapters={})
    for path in paths:
        directory = path.is_dir()
        species = read(path / "entity-rules.json" if directory else path)
        if repeated := species.keys() & rules["entity"].keys():
            raise ValueError(f"duplicate creature rule for {min(repeated)}")
        rules["entity"].update(species)
        if directory:
            for name in ("goal", "sound", "egg"):
                file = path / f"{name}-rules.json"
                if file.exists():
                    selected = read(file, str if name == "egg" else dict)
                    if missing := selected.keys() - species.keys():
                        raise ValueError(f"{file}: no entity rule for {min(missing)}")
                    rules[name].update(selected)
            goal_rules = {k: rules["goal"][k] for k in species if k in rules["goal"]}
            rules["adapters"].update(port_goal_bindings.adapters(path / "goal-rules.json", goal_rules))
    return rules


def bindings(row, entities, egg_rules):
    catalog = row["entities"]
    selected = port_entity_bindings.select(row["jar"], row["release"], catalog["supported"],
                                           entities, catalog["eggs"])
    if egg_rules:
        eggs = port_egg_bindings.select(row["jar"], row["release"], catalog, egg_rules)
        for key, binding in eggs.items():
            if "egg" in selected[key]:
                raise ValueError(f"{key}: egg already registered through entity rules")
            selected[key]["egg"] = binding["egg"]
    for key, spec in selected.items():
        if "egg" in spec and spec["egg"]["id"] not in catalog["eggs"]:
            raise ValueError(f"{key}: no verified constructor for {spec['egg']['id']}")
        spec["class"] = entities[key]["class"]
    return selected


def spawn_checks(port, row, policy):
    release = port_jar.Release(row["jar"], normalize=False)
    if release.sha256 != row["sha256"]:
        raise ValueError("release changed during spawn analysis")
    # An existing port can also have egg bindings for handwritten species.
    path = port_jar.safe_path(port / "egg-rules.json")
    eggs = read(path, str) if path.exists() else {}
    return bindings(dict(row, release=release), policy, {k: v for k, v in eggs.items() if k in policy})


def select(row, rules):
    catalog = row["entities"]
    selected = bindings(row, rules["entity"], rules.get("egg"))
    review = []
    adapters = rules.get("adapters", {})
    for key, spec in selected.items():
        for name in ("goal", "sound"):
            rule = rules[name].get(key)
            if rule is None:
                continue
            if (rule.get("class") != spec["class"] or rule.get("carrier", spec["carrier"]) != spec["carrier"]):
                raise ValueError(f"{key}: {name} rule targets a different class or carrier")
            if (name == "goal" and isinstance(rule.get("goals"), list)
                    and (any(isinstance(goal, dict) for goal in rule["goals"])
                         or any("rust" in spec for spec in adapters.get(key, {}).values()))):
                # Stateful adapters require the owning Rust type and callback implementation.
                review.append(dict(kind=name, path=key, reason="requires handwritten goal code"))
                del rules[name][key]
            if name == "sound" and rule.get("catalog_only"):
                review.append(dict(kind=name, path=key, reason="requires handwritten sound handling"))
                del rules[name][key]
    goals = (port_goals.select(row["classes"], rules["goal"], row["controllers"], adapters=adapters)
             if rules["goal"] else {})
    sounds = (port_mob_sounds.select(row["sounds"]["classes"], rules["sound"]) if rules["sound"] else {})
    palette = port_egg_bindings.colors(row["release"], catalog) if catalog["eggs"] else None
    return Creatures(selected, rules, goals, sounds, palette, review)


def bind(entries, paths):
    """Match on actual registered IDs. Never follow the manifest's port path to find policies."""
    if not paths:
        return {}
    rules = policies(paths)
    rows = port_goals.batch(entries, with_sounds=True)["releases"]
    selected, seen = {}, set()
    for row in rows:
        ids = rules["entity"].keys() & row["entities"]["supported"].keys()
        if not ids:
            continue
        if duplicate := seen & ids:
            raise ValueError(f"ambiguous creature provider for {min(duplicate)}")
        seen.update(ids)
        selected[row["jar"]] = (row, {name: {k: v for k, v in group.items() if k in ids}
                                     for name, group in rules.items()})
    if missing := rules["entity"].keys() - seen:
        raise ValueError(f"no supported entity factory for {min(missing)}")
    return selected


def attach(pair, selected):
    entry, release, declarations, _ = pair
    if entry["jar"] in selected:
        row, rules = selected[entry["jar"]]
        if row["sha256"] != release.sha256:
            raise ValueError("release changed during creature analysis")
        declarations["creatures"] = select(dict(row, release=release), rules)


def eggs(declarations):
    mobs = declarations.get("creatures")
    return {s["egg"]["id"] for s in mobs.species.values() if "egg" in s} if mobs else set()
