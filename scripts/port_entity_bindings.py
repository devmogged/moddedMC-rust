"""Turn reviewed living entity carriers and release declarations into native registrations."""

import hashlib
import json
import math
import re
import zipfile

import port_entities
import port_jar
from port_classfile import class_members
from port_spawns import resource


def labels(path, release, eggs):
    namespaces = {key.split(":")[0] for key in eggs if resource(key)}
    result = {}
    with zipfile.ZipFile(path) as archive:
        for namespace in namespaces:
            name = f"assets/{namespace}/lang/en_us.json"
            expected = release.hashes.get(("assets", name))
            try:
                info = archive.getinfo(name)
            except KeyError as error:
                raise ValueError(f"missing {name}") from error
            if not expected or info.file_size > port_jar.MAX_MEMBER:
                raise ValueError(f"missing or oversized {name}")
            raw = archive.read(name)
            if hashlib.sha256(raw).hexdigest() != expected:
                raise ValueError(f"{name} changed since release analysis")
            result[namespace] = port_jar.lang(raw, name)
    return result


def egg_label(egg, translations, release):
    namespace, item = egg.split(":")
    label = translations[namespace].get(f"item.{namespace}.{item}")
    if (not isinstance(label, str) or not label.strip() or not label.isprintable()
            or ("assets", f"assets/{namespace}/models/item/{item}.json") not in release.hashes):
        raise ValueError(f"{egg}: missing or ambiguous egg label or model")
    return label


def select(path, release, entities, policy, released_eggs=None):
    if not isinstance(policy, dict) or not policy:
        raise ValueError("expected a nonempty map of entity IDs to reviewed carriers")
    translations = labels(path, release, (v.get("egg") for v in policy.values() if isinstance(v, dict)))
    chosen, eggs = {}, set()
    shadows = None
    for key, rule in policy.items():
        if (not resource(key) or not isinstance(rule, dict)
                or rule.keys() - {"class", "carrier", "eyes", "egg", "extra_attributes"}
                or not resource(rule.get("carrier")) or not rule["carrier"].startswith("minecraft:")):
            raise ValueError(f"{key}: expected a reviewed vanilla carrier")
        if key not in entities or entities[key]["class"] != rule.get("class"):
            raise ValueError(f"{key}: unsupported or changed entity factory")
        row = entities[key]
        if any(op[0] == "immuneTo" for op in row["options"]):
            raise ValueError(f"{key}: block immunity requires native handling")
        # The source visitor reads base classes only; refuse a selected builder
        # whose exact bytecode owner may have a numeric version override.
        if shadows is None:
            shadows = class_members(release.hashes).numeric_shadows
        owner = row["attribute_builder"].rpartition(".")[0]
        if owner in shadows:
            raise ValueError(f"{key}: review versioned attribute builder {owner}")
        if "eyes" in rule and "eyes" in row:
            raise ValueError(f"{key}: the release already specifies eye height")
        eyes = row.get("eyes", rule.get("eyes", row.get("default_eyes")))
        width, height = row["size"]
        if type(eyes) not in (int, float) or not 0 < eyes <= height:
            raise ValueError(f"{key}: review eye height for this carrier")
        extra = rule.get("extra_attributes", {})
        if (not isinstance(extra, dict) or extra.keys() & row["attributes"].keys()
                or any(not resource(k) or not k.startswith("minecraft:") or type(v) not in (int, float)
                       or not math.isfinite(v) for k, v in extra.items())):
            raise ValueError(f"{key}: invalid or overlapping extra attributes")
        record = dict(carrier=rule["carrier"], dimensions=[width, height, eyes],
                      attributes=row["attributes"] | extra,
                      release_attributes=row["attributes"],
                      fire_immune=any(op[0] in {"m_20719_", "fireImmune"} for op in row["options"]))
        if "egg" in rule:
            egg = rule["egg"]
            if not resource(egg) or egg in eggs or key.split(":")[0] != egg.split(":")[0]:
                raise ValueError(f"{key}: invalid or repeated egg")
            if released_eggs and egg in released_eggs:
                binding = released_eggs[egg]
                if binding["entity"] != key:
                    raise ValueError(f"{egg}: registered for {binding['entity']}, not {key}")
                if owner := binding.get("versioned_supplier"):
                    raise ValueError(f"{egg}: review versioned spawn egg supplier {owner}")
                if binding["rarity"] != "common":
                    raise ValueError(f"{egg}: use --eggs for non-common eggs")
            eggs.add(egg)
            record["egg"] = dict(id=egg, label=egg_label(egg, translations, release))
        chosen[key] = record
    return chosen


def module(chosen):
    from port_native import literal

    with_fire = any(row["fire_immune"] for row in chosen.values())
    with_eggs = any("egg" in row for row in chosen.values())
    needs = ["mobs::require()?", "entities::require()?.require_extension(EntitiesExtension::MobGeometry)?"]
    uses = ["entities::{self, EntitiesExtension}", "mobs::{self, Mob}"]
    declarations = ["    let mobs = mobs::require().map_err(missing)?;",
                    "    let entities = entities::require().map_err(missing)?;"]
    if with_fire:
        needs.append("mobs::require_environment()?")
        declarations.append("    let environment = mobs::require_environment().map_err(missing)?;")
    if with_eggs:
        needs.extend(["items::require()?", "mobs::require_spawn_eggs()?"])
        uses.append("items::{self, Item}")
        declarations.extend(["    let items = items::require().map_err(missing)?;",
                             "    let eggs = mobs::require_spawn_eggs().map_err(missing)?;"])
    fields = ["    pub(crate) mob: Mob<'static>,", "    pub(crate) dimensions: [f32; 3],"]
    register = ["        mobs.add_mob(registry, &row.mob)?;",
                '        entities.mob_geometry(registry, row.mob.id, row.dimensions, false, "")?;']
    if with_fire:
        fields.append("    fire_immune: bool,")
        register.extend(["        if row.fire_immune {",
                         "            environment.set_fire_immune(registry, row.mob.id)?;", "        }"])
    if with_eggs:
        fields.append("    egg: Option<(&'static str, &'static str)>,")
        register.extend(["        if let Some((id, display_name)) = row.egg {",
                         "            items.add_item(", "                registry,", "                &Item {",
                         "                    id,", "                    display_name,",
                         '                    carrier: "minecraft:pig_spawn_egg",',
                         '                    model: "minecraft:item/pig_spawn_egg",',
                         "                },", "            )?;", "            eggs.bind(registry, id, row.mob.id)?;",
                         "        }"])
    lines = ["// Generated by scripts/port_native.py from registered entity factories and attribute events.",
             "use moddedmc_api::{", "    InterfaceUnavailable, RegistrationError, Registry,",
             *(f"    {name}," for name in sorted(uses)), "};", "",
             "pub(crate) fn require() -> Result<(), InterfaceUnavailable> {",
             *(f"    {need};" for need in needs), "    Ok(())", "}", "",
             "pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {",
             "    let missing = |_| RegistrationError::InvalidDefinition;", *declarations,
             "    for row in SPECIES {", *register, "    }", "    Ok(())", "}", "",
             "pub(crate) struct Species {", *fields, "}", "", "#[rustfmt::skip]",
             "pub(crate) const SPECIES: &[Species] = &["]
    for key, row in chosen.items():
        sizes = ", ".join(literal(float(v)) for v in row["dimensions"])
        lines.extend(["    Species {", f'        mob: Mob {{ id: "{key}", carrier: "{row["carrier"]}", attributes: &['])
        lines.extend(f'            ("{k}", {float(v)!r}),' for k, v in row["attributes"].items())
        lines.extend(["        ] },", f"        dimensions: [{sizes}],"])
        if with_fire:
            lines.append(f'        fire_immune: {str(row["fire_immune"]).lower()},')
        if with_eggs:
            egg = row.get("egg")
            value = f'Some(("{egg["id"]}", {literal(egg["label"])}))' if egg else "None"
            lines.append(f"        egg: {value},")
        lines.append("    },")
    lines.extend(["];", ""])
    return "\n".join(lines).encode()


def scenario(package, chosen, *, restart=False):
    """Exercise each reviewed egg, or use the registered species factory directly."""
    if not re.fullmatch("[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("invalid package name")
    if not 1 <= len(chosen) <= 256:
        raise ValueError("choose between one and 256 reviewed species for a scenario")
    width = math.ceil(math.sqrt(len(chosen)))
    corner = 1024 + 16 * width - 1
    lines = [f"mods target/mods/{package}.mmc", "start", "cmd difficulty normal",
             "cmd gamerule minecraft:spawn_mobs false", "cmd time set midnight",
             f"cmd forceload add 1024 1024 {corner} {corner}"]
    spawns, checks, saved = [], [], []
    for i, (key, row) in enumerate(chosen.items()):
        x, z = 1031 + 16 * (i % width), 1032 + 16 * (i // width)
        lines.extend([f"# @case {key} spawn setup",
                      f"await-cmd 45 ^Test passed && execute if loaded {x} 152 {z}",
                      f"cmd fill {x-5} 151 {z-6} {x+7} 151 {z+6} minecraft:stone",
                      f"cmd fill {x-5} 152 {z-6} {x+7} 171 {z+6} minecraft:air"])
        spawns.append(f"# @case {key} spawn setup")
        if egg := row.get("egg"):
            lines.extend([f"cmd setblock {x} 152 {z} minecraft:dispenser[facing=up]",
                          f'cmd item replace block {x} 152 {z} container.0 with {egg["id"]}'])
            spawns.append(f"cmd setblock {x-1} 152 {z} minecraft:redstone_block")
        else:
            spawns.append(f"cmd summon {key} {x}.5 152 {z}.5")
        # Handwritten carrier adjustments such as the size of a slime colony may
        # already be changing by its first tick. Assert all upstream overrides.
        attrs = ",".join(f'{{id:"{name}",base:{float(value)!r}d}}'
                         for name, value in row.get("release_attributes", {}).items())
        attributes = f",attributes:[{attrs}]" if attrs else ""
        carrier = f'type={row["carrier"]},' if "carrier" in row else ""
        species = f'data:{{moddedmc:{{mob:"{key}"}}}}'
        identity = f'nbt={{{species}{attributes}}}'
        mob = f'{carrier}x={x}.5,y=153,z={z}.5,distance=..5,{identity}'
        checks.extend([f"# @case {key} spawn check", f"await-cmd 5 ^Test passed && execute if entity @e[{mob}]"])
        if restart:
            # Pin the individual before unfreezing. The restored mob may have moved.
            checks.extend([f"cmd tag @e[{mob}] add port_spawned", "await 5 Added tag"])
            saved.extend([f"# @case {key} spawn reload",
                          rf"await-cmd 30 ^Test passed\. Count: 1$ && execute if entity @e[tag=port_spawned,{carrier}{identity}]",
                          rf"await-cmd 5 ^Test passed\. Count: 1$ && execute if entity @e[nbt={{{species}}}]"])
        if row["fire_immune"]:
            checks.extend([f"cmd damage @e[{mob},limit=1] 5 minecraft:in_fire",
                           "await 5 ^Target is invulnerable to the given damage type"])
    lines.extend(["# @shared setup", "cmd tick freeze", "await 10 The game is frozen", *spawns,
                  "# @shared setup", "cmd tick step 5", *checks, "# @shared cleanup", "cmd tick unfreeze"])
    if restart:
        lines.extend(["stop", "start", f"cmd forceload add 1024 1024 {corner} {corner}", *saved, "# @shared cleanup"])
    reject = "reject-log" if restart else "reject"
    lines.extend([f"{reject} (?i)panicked|trapped|failed to register", "stop", ""])
    return "\n".join(lines).encode()


def run(args):
    release, catalog = port_entities.scan(args.jar)
    entities, review = catalog["supported"], catalog["review"]
    chosen = {}
    if args.entities is not True:
        policy = port_jar.decode(args.entities.read_bytes(), args.entities)[0]
        chosen = select(args.jar, release, entities, policy, catalog["eggs"])
    if args.json:
        report = dict(sha256=release.sha256, entities=entities, review=review, selected=chosen)
        if "factory_review" in catalog:
            report["factory_review"] = catalog["factory_review"]
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(f"{len(entities)} living entity definitions, {len(review)} other registered types. "
              f"Selected {len(chosen)}. Review AI, carrier defaults, builder options and client behavior.")
    if not (args.write or args.check or args.scenario):
        return 0
    if not chosen or not args.init and not (args.port / "Cargo.toml").is_file():
        raise ValueError("provide reviewed entity rules and a port with Cargo.toml or --init")
    files, previous = {}, {}
    if args.init:
        from port_native import crate
        files.update(crate(args.port, args.description, entities=True))
        files[args.port / "entity-rules.json"] = (json.dumps(policy, indent=2) + "\n").encode()
    if args.write or args.check:
        output = args.port / "src/release_entities.rs"
        files[output] = module(chosen)
        if args.against:
            old, before = port_entities.scan(args.against)
            previous[output] = module(select(args.against, old, before["supported"], policy, before["eggs"]))
    if args.scenario:
        if args.scenario.exists() or args.scenario.suffix != ".txt" or args.eat:
            raise ValueError("choose a new .txt scenario without --eat")
        files[args.scenario] = scenario(args.port.name, chosen, restart=args.entity_restart)
    changes = port_jar.changed_files(files, previous, not args.check)
    if args.check:
        return int(bool(changes))
    port_jar.write_files(changes)
    return 0
