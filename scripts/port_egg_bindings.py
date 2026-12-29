"""Generate spawn egg item registrations for mobs that already have a native implementation."""

import json
import re
from collections import defaultdict

import port_entities
import port_entity_bindings as bindings
import port_jar
from port_spawns import resource

COLORS = "release-egg-colors.json"


def colors(release, catalog):
    """Also cover eggs whose native creature behavior still needs work."""
    rows = catalog["eggs"]
    if not rows:
        raise ValueError("no supported spawn egg constructors")
    for key, row in sorted(rows.items()):
        if owner := row.get("versioned_supplier"):
            raise ValueError(f"{key}: review versioned spawn egg supplier {owner}")
    entries = ",\n".join(f'    {json.dumps(key)}: {json.dumps(row["colors"])}' for key, row in sorted(rows.items()))
    return ('{\n  "sha256": "' + release.sha256 + '",\n  "colors": {\n' + entries + '\n  }\n}\n').encode()


def select(path, release, catalog, policy):
    if not isinstance(policy, dict) or not policy:
        raise ValueError("expected a nonempty map of existing mob IDs to vanilla egg items")
    by_kind = defaultdict(list)
    for key, egg in catalog["eggs"].items():
        by_kind[egg["entity"]].append((key, egg))
    selected = {}
    for kind, carrier in policy.items():
        if (not resource(kind) or not isinstance(carrier, str)
                or not re.fullmatch(r"minecraft:[a-z0-9_]+_spawn_egg", carrier)):
            raise ValueError(f"{kind}: expected a vanilla spawn egg carrier")
        if len(by_kind[kind]) != 1:
            raise ValueError(f"{kind}: expected exactly one supported spawn egg binding")
        key, egg = by_kind[kind][0]
        if kind.split(":")[0] != key.split(":")[0]:
            raise ValueError(f"{key}: cross-namespace binding needs review")
        if owner := egg.get("versioned_supplier"):
            raise ValueError(f"{key}: review versioned spawn egg supplier {owner}")
        entity = catalog["supported"].get(kind)
        fire = bool(entity and any(op[0] in {"m_20719_", "fireImmune"} for op in entity["options"]))
        selected[kind] = dict(egg=dict(id=key, carrier=carrier, rarity=egg["rarity"]), fire_immune=fire)
    translations = bindings.labels(path, release, (row["egg"]["id"] for row in selected.values()))
    for row in selected.values():
        egg = row["egg"]
        egg["label"] = bindings.egg_label(egg["id"], translations, release)
    return selected


def module(selected, port=None, *, entity_rules=None):
    from port_native import literal

    # With separate entity and egg modules the entity registration owns immunity.
    entities = entity_rules or {}
    if port is not None and (rules := port / "entity-rules.json").exists():
        entities = port_jar.decode(port_jar.safe_path(rules).read_bytes(), rules)[0]
        if not isinstance(entities, dict) or any(not isinstance(row, dict) for row in entities.values()):
            raise ValueError(f"{rules}: invalid entity rules")
    if duplicate := {kind for kind in selected.keys() & entities.keys() if "egg" in entities[kind]}:
        raise ValueError(f"{min(duplicate)}: egg already registered through entity rules")
    rows, immune = [], []
    rare = any(row["egg"]["rarity"] != "common" for row in selected.values())
    for kind, row in selected.items():
        egg = row["egg"]
        carrier = egg["carrier"]
        model = carrier.replace("minecraft:", "minecraft:item/")
        rarity = f', rarity: "{egg["rarity"]}"' if rare else ""
        if row["fire_immune"] and kind not in entities:
            immune.append(f'    environment.set_fire_immune(registry, "{kind}")?;')
        rows.extend([f'    Egg {{ kind: "{kind}"{rarity}, item: Item {{',
                     f'        id: "{egg["id"]}", display_name: {literal(egg["label"])},',
                     f'        carrier: "{carrier}", model: "{model}",', '    } },'])
    fields = ["    rarity: &'static str,"] if rare else []
    require = ["    items::require()?;", "    mobs::require_spawn_eggs()?;"]
    bind = ["    let eggs = mobs::require_spawn_eggs().map_err(|_| RegistrationError::InvalidDefinition)?;"]
    if immune:
        require.append("    mobs::require_environment()?;")
        bind.extend(["    let environment =",
                     "        mobs::require_environment().map_err(|_| RegistrationError::InvalidDefinition)?;",
                     *immune])
    register = ["    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;"]
    if rare:
        require.append("    items::require_defaults()?;")
        register.append("    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;")
    register.append("    for egg in EGGS {")
    if rare:
        register.extend(['        if egg.rarity != "common" {', '            let data = fastnbt::nbt!({',
                         '                "id": (egg.item.carrier),',
                         '                "components": {"minecraft:rarity": (egg.rarity)},', '            });',
                         '            let nbt = fastnbt::to_bytes(&data).map_err(|_| RegistrationError::InvalidDefinition)?;',
                         '            defaults.add_item(registry, &egg.item, &nbt)?;', '            continue;', '        }'])
    return "\n".join([
        "// Generated by scripts/port_native.py from registered spawn egg constructors.",
        "use moddedmc_api::{", "    InterfaceUnavailable, RegistrationError, Registry,",
        "    items::{self, Item},", "    mobs,", "};", "",
        "pub(crate) struct Egg {", "    pub(crate) kind: &'static str,", "    pub(crate) item: Item<'static>,",
        *fields, "}", "", "#[rustfmt::skip]", "pub(crate) const EGGS: &[Egg] = &[", *rows, "];", "",
        "pub(crate) fn require() -> Result<(), InterfaceUnavailable> {", *require, "    Ok(())", "}", "",
        "pub(crate) fn register_items(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {",
        *register, "        items.add_item(registry, &egg.item)?;", "    }", "    Ok(())", "}", "",
        "pub(crate) fn bind(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {",
        *bind, "    for egg in EGGS {", "        eggs.bind(registry, egg.item.id, egg.kind)?;", "    }",
        "    Ok(())", "}", "",
    ]).encode()


def run(args):
    release, catalog = port_entities.scan(args.jar)
    policy = None if args.eggs is True else port_jar.decode(args.eggs.read_bytes(), args.eggs)[0]
    chosen = {} if args.eggs is True else select(args.jar, release, catalog, policy)
    if args.json:
        print(json.dumps(dict(sha256=release.sha256, eggs=catalog["eggs"], selected=chosen), indent=2, sort_keys=True))
    else:
        print(f'{len(catalog["eggs"])} supported egg bindings. Selected {len(chosen)} existing native mobs.')
    if not (args.write or args.check or args.scenario):
        return 0
    if not (args.port / "Cargo.toml").is_file() or (args.scenario and not chosen):
        raise ValueError("provide a port with Cargo.toml and egg rules for a scenario")
    files, previous = {}, {}
    if args.write or args.check:
        output = args.port / "src/release_eggs.rs"
        palette = args.port / COLORS
        files[palette] = colors(release, catalog)
        if chosen:
            files[output] = module(chosen, args.port)
        if args.against:
            old, before = port_entities.scan(args.against)
            if any(row["entity"] != catalog["eggs"].get(key, {}).get("entity")
                   for key, row in before["eggs"].items()):
                raise ValueError("review renamed or retargeted eggs")
            previous[palette] = colors(old, before)
            if chosen:
                previous[output] = module(select(args.against, old, before, policy), args.port)
    if args.scenario:
        if args.scenario.exists() or args.scenario.suffix != ".txt" or args.eat:
            raise ValueError("choose a new .txt scenario without --eat")
        files[args.scenario] = bindings.scenario(args.port.name, chosen)
    changes = port_jar.changed_files(files, previous, not args.check)
    if args.check:
        return int(bool(changes))
    port_jar.write_files(changes)
    return 0
