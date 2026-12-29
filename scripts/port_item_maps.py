"""Compile owned NeoForge composting and furnace data maps and exercise the resulting items."""

import argparse
import json
import re
import struct
import sys
import zipfile
from pathlib import Path

from port_cooking import sprint
from port_crafting import item, opening
from port_jar import Release, decode, safe_path, write_files

OUTPUT = "src/release_item_maps.rs"
COMPOST = "neoforge/data_maps/item/compostables.json"
FUEL = "neoforge/data_maps/item/furnace_fuels.json"


def scalar(path, value):
    if path == COMPOST:
        if isinstance(value, dict):
            if value.keys() - {"chance", "can_villager_compost"} or value.get("can_villager_compost", False) is not False:
                raise ValueError("review villager or extended composting")
            value = value.get("chance")
        if type(value) not in (int, float) or not 0 < value <= 1:
            raise ValueError("expected a positive composting probability")
        # The source codec and native ABI use floats. A positive JSON number
        # that rounds to zero is not source-compostable, but the native
        # registered zero chance would still admit the item at level zero.
        if struct.unpack(">f", struct.pack(">f", value))[0] == 0:
            raise ValueError("expected a positive f32 composting probability")
        return float(value)
    if isinstance(value, dict) and value.keys() == {"burn_time"}:
        value = value["burn_time"]
    if type(value) is not int or not 1 <= value <= 32767:
        raise ValueError("expected a positive burn time that fits a saved furnace")
    return value


def entries(release, path, tags):
    if path in release.issues:
        raise ValueError(release.issues[path])
    data = release.data[path][0]
    if (not isinstance(data, dict) or data.keys() - {"values", "remove", "replace"}
            or data.get("replace", False) is not False or not isinstance(data.get("values"), dict)
            or not isinstance(data.get("remove", []), list)):
        raise ValueError("review conditional or replacing data map")
    values = {}
    for key, raw in data["values"].items():
        if key.startswith("#"):
            tag = item(key[1:])
            if tag not in tags:
                raise ValueError(f"review members of {key}")
            ns, name = tag.split(":")
            source = f"{ns}/tags/item/{name}.json"
            value = release.data.get(source, (None,))[0]
            if (source in release.issues or not isinstance(value, dict) or value.keys() != {"values"}
                    or not isinstance(value["values"], list) or not value["values"]):
                raise ValueError(f"expected a local, nonempty item tag for {key}")
            keys = value["values"]
        else:
            keys = [key]
        for key in keys:
            key = item(key)
            if key in values:
                raise ValueError(f"ambiguous data map entry {key}")
            values[key] = raw
    # NeoForge applies removals after expanding the additions in this file.
    removed = []
    for key in data.get("remove", []):
        if item(key) not in values:
            raise ValueError(f"review removal outside this map: {key}")
        del values[key]
        removed.append(key)
    return values, sorted(removed)


def collect(release, items, blocks, review, *, policy=None):
    """In projects take only generated subjects. In a reviewed port take the whole owned map."""
    tags = set()
    if policy is not None:
        if (not isinstance(policy, dict) or policy.keys() - {"namespace", "tags", "item_fuels"}
                or not isinstance(policy.get("namespace"), str)
                or not all(isinstance(policy.get(k, []), list) for k in ("tags", "item_fuels"))):
            raise ValueError("expected a namespace and optional lists of tags and item_fuels")
        namespace = policy["namespace"]
        item(namespace + ":check")
        if namespace == "minecraft":
            raise ValueError("expected a mod-owned namespace")
        tags = {item(tag) for tag in policy.get("tags", [])}
        items = {item(key) for key in policy.get("item_fuels", [])}
        if any(not name.startswith(namespace + ":") for name in tags | items):
            raise ValueError("expected owned tags and item fuels")
    result = dict(compost={}, item_fuels={}, block_fuels={}, excluded=[])
    for path in (COMPOST, FUEL):
        if path not in release.data:
            continue
        try:
            values, removed = entries(release, path, tags)
            if path == COMPOST and removed:
                raise ValueError("review removed composting entries")
            if policy is None and removed:
                raise ValueError("review removed fuels")
            if policy is not None and any(not key.startswith(namespace + ":") for key in removed):
                raise ValueError("review foreign removals")
            result["excluded"] = removed
        except ValueError as error:
            review.append(dict(kind="item_map", path=path, reason=str(error)))
            continue
        for key, raw in sorted(values.items()):
            try:
                if policy is not None:
                    if not key.startswith(namespace + ":"):
                        raise ValueError("foreign item")
                elif key not in items and key not in blocks:
                    raise ValueError("no generated item or block")
                value = scalar(path, raw)
                if path == COMPOST:
                    result["compost"][key] = value
                elif key in items:
                    result["item_fuels"][key] = value
                else:
                    owner, name = key.split(":")
                    if policy is not None and ("assets", f"assets/{owner}/blockstates/{name}.json") not in release.hashes:
                        raise ValueError("review standalone fuel or missing block state")
                    result["block_fuels"][key] = value
            except ValueError as error:
                review.append(dict(kind="item_map", path=path, item=key, reason=str(error)))
    if policy is not None and items - result["item_fuels"].keys():
        raise ValueError("review missing standalone fuels")
    return result


# Direct membership in the original 1.20.1 furnace table, not every wooden item.
# Legacy ForgeHooks resolves its vanilla fallback from AbstractFurnaceBlockEntity.getFuel().
WOOD_1201 = dict(wooden_doors=200, wooden_trapdoors=300, fence_gates=300, wooden_fences=300,
                 planks=300, wooden_stairs=300, wooden_slabs=150, wooden_buttons=100,
                 wooden_pressure_plates=300, signs=200, hanging_signs=800)


def literal_members(release, name, *, optional=False):
    path = f"minecraft/tags/item/{name}.json"
    if optional and path not in release.data and path not in release.issues:
        return set()
    rec = release.data.get(path)
    if path in release.issues or not rec or not isinstance(rec[0], dict):
        raise ValueError(f"missing or invalid fuel tag: {path}")
    value = rec[0]
    if (value.keys() - {"values", "replace"} or value.get("replace", False) is not False
            or not isinstance(value.get("values"), list)):
        raise ValueError(f"review non-additive fuel tag: {path}")
    # Nested/optional/foreign lookups are intentionally not approximated.
    return {item(key) for key in value["values"]}


def fuel_loader(jar_path, namespace, mode):
    """The 1.20.1 vanilla tag table does not apply to arbitrary data packs."""
    import tomllib
    with zipfile.ZipFile(jar_path) as jar:
        neo = mode in {"neoforge_map", "registrate_items"}
        path = "META-INF/neoforge.mods.toml" if neo else "META-INF/mods.toml"
        def small(name):
            infos = [f for f in jar.infolist() if f.filename == name]
            if len(infos) != 1 or infos[0].file_size > 1 << 20:
                raise ValueError("missing or ambiguous fuel loader metadata: " + name)
            return jar.read(infos[0])
        meta = tomllib.loads(small(path).decode("utf-8-sig"))
        if meta.get("modLoader") != "javafml" or not any(
                r.get("modId") == namespace for r in meta.get("mods", []) if isinstance(r,dict)):
            raise ValueError("fuel loader does not declare " + namespace)
        if not neo:
            pack = decode(small("pack.mcmeta"), "pack.mcmeta")[0].get("pack", {})
            deps = meta.get("dependencies", {}).get(namespace, [])
            if (pack.get("forge:data_pack_format",pack.get("pack_format")) != 15
                    or not any(d.get("modId") == "forge" and d.get("mandatory") is True
                               and d.get("versionRange","").startswith("[47.") for d in deps)):
                raise ValueError("expected a Forge 47 / 1.20.1 data release")


def released_fuels(release, policy):
    namespace = policy.get("namespace")
    if (set(policy) - {"namespace","item_fuels","release_fuels","held_above_u16","admitted_above_u16"}
            or not isinstance(namespace,str) or namespace == "minecraft"):
        raise ValueError("expected fuel policy for a declared mod")
    sources = policy["release_fuels"]
    if not isinstance(sources,dict) or len(sources) != 1:
        raise ValueError("expected one reviewed fuel authority")
    mode, rules = next(iter(sources.items()))
    fuel_loader(release.source_path, namespace, mode)
    if mode == "neoforge_map":
        if rules != FUEL or rules not in release.data or rules in release.issues:
            raise ValueError("missing unconditional NeoForge furnace fuel map")
        values, excluded = entries(release, rules, set())
        values = {k: v.get("burn_time") if isinstance(v,dict) and set(v)=={"burn_time"} else v
                  for k,v in values.items()}
    elif mode == "forge_1_20_1_item_tags":
        if not isinstance(rules,list) or not rules or not set(rules) <= WOOD_1201.keys() or len(set(rules)) != len(rules):
            raise ValueError("review original vanilla fuel tag")
        values, excluded = {}, []
        nonflammable = literal_members(release, "non_flammable_wood", optional=True)
        for tag in rules:
            for key in sorted(literal_members(release, tag) - nonflammable):
                if key in values and values[key] != WOOD_1201[tag]:
                    raise ValueError("overlapping released fuel tags")
                values[key] = WOOD_1201[tag]
    elif mode == "registrate_items":
        from port_registrate import item_burn_times
        values, excluded = item_burn_times(release, namespace, rules), []
    else:
        raise ValueError("unknown item fuel authority")
    standalone = policy.get("item_fuels",[])
    held = policy.get("held_above_u16",[])
    admitted = policy.get("admitted_above_u16",[])
    if (not isinstance(held,list) or not isinstance(standalone,list) or not isinstance(admitted,list)
            or any(not isinstance(key,str) for key in [*standalone,*held,*admitted])
            or len(standalone)!=len(set(standalone)) or len(held)!=len(set(held))
            or len(admitted)!=len(set(admitted)) or set(held) & set(admitted)
            or not set(standalone) <= values.keys()):
        raise ValueError("expected distinct reviewed standalone, held and admitted wide fuels")
    actual_held, actual_admitted = set(), set()
    result = dict(compost={}, item_fuels={}, block_fuels={}, excluded=excluded)
    for key, ticks in sorted(values.items()):
        if (item(key).split(":")[0] != namespace or type(ticks) is not int or not 1 <= ticks <= 2**31-1):
            raise ValueError("invalid owned fuel: " + key)
        if ticks > 65535:
            if key not in admitted:
                actual_held.add(key)
                continue
            actual_admitted.add(key)
        ns, name = key.split(":")
        is_block = ("assets",f"assets/{ns}/blockstates/{name}.json") in release.hashes
        if is_block == (key in standalone):
            raise ValueError("missing or misclassified item/block fuel: " + key)
        result["block_fuels" if is_block else "item_fuels"][key] = ticks
    if (actual_held != set(held) or actual_admitted != set(admitted)
            or not (result["item_fuels"] or result["block_fuels"])):
        raise ValueError("review missing, admitted or newly oversized furnace fuel")
    return result


def native_item_fuel_default_lines():
    # Runtime carrier/admission belongs to the caller. This is only the exact
    # component shape already used by native standalone fuel registration.
    return [
        "",
        "pub(crate) fn item_fuel_component(id: &str) -> Option<(&'static str, fastnbt::Value)> {",
        "    item_fuel(id).map(|burn_time| {",
        "        (",
        '            "minecraft:cooking_fuel",',
        '            fastnbt::nbt!({"burn_time": burn_time}),',
        "        )",
        "    })",
        "}",
        "",
        "pub(crate) fn item_fuel_defaults(",
        "    id: &str,",
        "    carrier: &str,",
        ") -> Result<Option<Vec<u8>>, moddedmc_api::RegistrationError> {",
        "    let Some((key, value)) = item_fuel_component(id) else {",
        "        return Ok(None);",
        "    };",
        "    let components =",
        "        fastnbt::Value::Compound(std::collections::HashMap::from([(key.into(), value)]));",
        "    fastnbt::to_bytes(&std::collections::HashMap::from([",
        '        ("id", fastnbt::Value::String(carrier.into())),',
        '        ("components", components),',
        "    ]))",
        "    .map(Some)",
        "    .map_err(|_| moddedmc_api::RegistrationError::InvalidDefinition)",
        "}",
    ]


def render_locked_native_item_fuel_defaults(raw, before, after):
    """Append the native fuel wire shape without changing any protected item map operand."""
    key = "native_item_fuel_defaults"
    if (not isinstance(before, dict) or not isinstance(after, dict) or key in before
            or after.get(key) is not True
            or {name: value for name, value in after.items() if name != key} != before):
        raise ValueError("retained item fuel render may only append the native defaults binding")
    namespace = before.get("namespace")
    selected = before.get("item_fuels")
    held = before.get("held_above_u16", [])
    admitted = before.get("admitted_above_u16", [])
    if (not isinstance(namespace, str) or not isinstance(selected, list) or not selected
            or not isinstance(held, list) or not isinstance(admitted, list)
            or any(not isinstance(name, str) or item(name) != name
                   or not name.startswith(namespace + ":") for name in [*selected, *held, *admitted])
            or len(selected) != len(set(selected)) or len(held) != len(set(held))
            or len(admitted) != len(set(admitted)) or set(held) & set(admitted)):
        raise ValueError("retained item fuel policy lacks exact owned standalone keys")
    text = raw.decode("utf-8")
    header = ("// Generated by scripts/port_item_maps.py from the release data maps.\n"
              "#[rustfmt::skip]\npub fn item_fuel(id: &str) -> Option<i32> {\n"
              "    match id {\n")
    end = "        _ => None,\n    }\n}\n"
    if (not text.startswith(header) or text.count(header) != 1 or text.count(end) != 1
            or not text.endswith("\n") or "\r" in text
            or "fn item_fuel_component(" in text or "fn item_fuel_defaults(" in text):
        raise ValueError("expected exact unbound retained item fuel rows")
    entries = text[len(header):].split(end, 1)[0]
    fuels = {}
    for line in entries.splitlines():
        row = re.fullmatch(r'        "([a-z0-9_.-]+:[a-z0-9_./-]+)" => Some\(([0-9]+)\),', line)
        if row is None:
            raise ValueError("invalid retained item fuel operand")
        name, ticks = row[1], int(row[2])
        if name in fuels or not name.startswith(namespace + ":") or not 1 <= ticks <= 2**31 - 1:
            raise ValueError("invalid retained item fuel operand")
        fuels[name] = ticks
    if (not fuels or set(fuels) != set(selected) - set(held)
            or set(fuels) & set(held)
            or {name for name, ticks in fuels.items() if ticks > 65535} != set(admitted) & set(fuels)
            or ("release_fuels" not in before and any(ticks > 32767 for ticks in fuels.values()))):
        raise ValueError("retained item fuel rows differ from the exact prior admitted standalone keys")
    return raw + ("\n".join(native_item_fuel_default_lines()) + "\n").encode()


def reviewed(release, policy):
    binding = isinstance(policy, dict) and "native_item_fuel_defaults" in policy
    if binding:
        if policy["native_item_fuel_defaults"] is not True:
            raise ValueError("native item fuel defaults binding must be true")
        policy = {key: value for key, value in policy.items() if key != "native_item_fuel_defaults"}
    if isinstance(policy,dict) and "release_fuels" in policy:
        maps = released_fuels(release, policy)
    else:
        review = []
        maps = collect(release, (), (), review, policy=policy)
        if review:
            first = review[0]
            raise ValueError(f"{first.get('item', first['path'])}: {first['reason']}")
        if not any(maps.values()):
            raise ValueError("no supported item maps")
    if binding and not maps["item_fuels"]:
        raise ValueError("native fuel defaults require reviewed standalone item fuels")
    return maps


def module(maps, *, standalone=False, native_item_fuel_defaults=False):
    if type(native_item_fuel_defaults) is not bool:
        raise ValueError("native fuel defaults binding must be Boolean")
    # Generated projects attach standalone fuel directly to their item profiles.
    rows = ["// Generated by scripts/port_item_maps.py from the release data maps."]
    if standalone and maps["item_fuels"]:
        rows += ["#[rustfmt::skip]", "pub fn item_fuel(id: &str) -> Option<i32> {", "    match id {"]
        rows.extend(f'        "{key}" => Some({ticks}),' for key, ticks in maps["item_fuels"].items())
        rows += ["        _ => None,", "    }", "}"]
    needs, body = [], []
    for field, interface in (("compost", "compostability"), ("block_fuels", "block_defaults")):
        if not maps[field]:
            continue
        needs.append(f"    items::require_{interface}()?;")
        body.append(f"    let api = items::require_{interface}().map_err(|_| RegistrationError::InvalidDefinition)?;")
        if len(maps[field]) == 1:
            (key, value), = maps[field].items()
            body += ["    {", f'        let (key, value) = ("{key}", {value});']
        else:
            body.append("    for (key, value) in [")
            body.extend(f'        ("{key}", {value}),' for key, value in maps[field].items())
            body.append("    ] {")
        if field == "compost":
            body.append("        api.register(registry, key, value)?;")
        else:
            body.extend(['        let data = fastnbt::nbt!({"id": "minecraft:paper", "count": 1,',
                         '            "components": {"minecraft:cooking_fuel": {"burn_time": value}}});',
                         "        let bytes = fastnbt::to_bytes(&data).map_err(|_| RegistrationError::InvalidDefinition)?;",
                         "        api.set(registry, key, &bytes)?;"])
        body.append("    }")
    if needs:
        rows += ["use moddedmc_api::{InterfaceUnavailable, RegistrationError, Registry, items};",
                 "", "pub fn start() -> Result<(), InterfaceUnavailable> {", *needs, "    Ok(())", "}", "",
                 "#[rustfmt::skip]", "pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {",
                 *body, "    Ok(())", "}"]
    if native_item_fuel_defaults:
        if not standalone or not maps["item_fuels"]:
            raise ValueError("native fuel defaults require standalone item fuel rows")
        rows.extend(native_item_fuel_default_lines())
    return ("\n".join(rows) + "\n").encode()


def steps(maps):
    jobs = [("compost", key, value) for key, value in maps["compost"].items()]
    jobs.extend(("fuel", key, ticks) for group in ("item_fuels", "block_fuels") for key, ticks in maps[group].items())
    jobs.extend(("excluded", key, 0) for key in maps["excluded"])
    if not jobs:
        return
    yield "cmd tick freeze"
    yield "await 10 The game is frozen"
    yield "cmd fill 0 151 5 15 151 15 minecraft:stone"
    for start in range(0, len(jobs), 64):
        yield "cmd fill 0 152 5 15 154 15 minecraft:air"
        checks = []
        for index, (kind, key, value) in enumerate(jobs[start:start + 64]):
            x, z = index % 8 * 2, 6 + index // 8
            pos = f"{x} 152 {z}"
            label = f"# {kind} {item(key)}"
            yield label
            if kind == "compost":
                # A valid item always raises level zero. Only guaranteed successes can be stacked.
                count = 3 if value == 1 else 1
                yield f"cmd setblock {pos} minecraft:composter[level=0]"
                yield (f'cmd setblock {x} 153 {z} minecraft:hopper[facing=down]'
                       f'{{Items:[{{Slot:0b,id:"{key}",count:{count}}}]}}')
                condition = (f"if block {pos} minecraft:composter[level={count}] "
                             f"unless data block {x} 153 {z} Items[0]")
            else:
                yield (f'cmd setblock {pos} minecraft:furnace{{Items:[{{Slot:0b,id:"minecraft:raw_iron",count:1}},'
                       f'{{Slot:1b,id:"{key}",count:1}}]}}')
                if kind == "excluded":
                    condition = f'if block {pos} minecraft:furnace[lit=false] if data block {pos} Items[{{Slot:1b,id:"{key}"}}]'
                else:
                    # Keep the legacy unsigned Short image; longer fuels use a full Int.
                    if value <= 65535:
                        saved = f"{value if value <= 32767 else value - 65536}s"
                    else:
                        saved = str(value)
                    condition = f"if data block {pos} {{lit_total_time:{saved}}} unless data block {pos} Items[{{Slot:1b}}]"
            checks.extend([label, f"await-cmd 3 ^Test passed$ && execute {condition}"])
        yield from sprint(24)
        yield from checks
    yield "cmd fill 0 152 5 15 154 15 minecraft:air"
    yield "cmd kill @e[type=minecraft:item,x=0,y=151,z=5,dx=15,dy=4,dz=10]"
    yield "cmd tick unfreeze"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--port", required=True, type=Path)
    parser.add_argument("--scenario", type=Path)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args(argv)
    try:
        port = args.port
        if not (port / "Cargo.toml").is_file():
            raise ValueError("expected an existing native port")
        rule = safe_path(port / "maps-rules.json")
        policy = decode(rule.read_bytes(), rule)[0]
        maps = reviewed(Release(args.jar), policy)
        output = safe_path(port / OUTPUT)
        expected = module(maps, standalone=True, native_item_fuel_defaults=(
            isinstance(policy, dict) and policy.get("native_item_fuel_defaults") is True))
        if args.write and output.exists() and output.read_bytes().replace(b"\r\n", b"\n") != expected:
            raise ValueError("existing item maps differ, use --modules to refresh reviewed files")
        pending = {output: expected} if args.write and not output.exists() else {}
        if args.scenario:
            if args.scenario.exists() or args.scenario.suffix != ".txt":
                raise ValueError("choose a new .txt scenario")
            lines = opening([port.name]) + list(steps(maps)) + ["bot quit", "stop"]
            pending[args.scenario] = ("\n".join(lines) + "\n").encode()
        write_files(pending)
        print(json.dumps(maps, indent=2))
    except (ValueError, OSError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    sys.exit(main())
