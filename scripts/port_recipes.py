#!/usr/bin/env python3
"""Generate an isolated recipe add-on and exercise its recipes in one server session."""

import argparse
import fnmatch
import hashlib
import json
import re
import shutil
import sys
import tempfile
import time
import zipfile
from collections import Counter, defaultdict
from pathlib import Path

from port_basin import BASIN_TYPES, NEO_FLUID_INPUTS
from port_bottling import TYPES as BOTTLING_TYPES
from port_cooking import STATIONS
from port_conditions import bind, evaluate, mod_list, predicate
from port_crafting import TYPES, opening, scenario
from port_depot import TYPES as DEPOT_TYPES
from port_processing import FAN_TYPES, GRIND_TYPES
from port_mechanical import TYPE as MECHANICAL
from port_pot import TYPE as POT
from port_board import TYPE as BOARD
from port_jar import (CONDITIONS, Release, condition_fields, decode, native_manifest, plan, scaffold,
                      resource_items, target_recipe, write_files)
from port_trial import build_and_run, new_workspace

FAMILIES = {
    "craft": TYPES, "stonecut": {"minecraft:stonecutting"}, "cook": set(STATIONS),
    "smith": {"minecraft:smithing_transform"},
    "basin": BASIN_TYPES, "bottling": BOTTLING_TYPES, "grind": GRIND_TYPES, "fan": FAN_TYPES, "depot": DEPOT_TYPES,
    "mechanical": {MECHANICAL}, "pot": {POT}, "board": {BOARD},
}
MACHINE_MODULE = "src/release_machine_recipes.rs"
# Named profiles tie the complete native envelope to a real released family.
# Transitional flags remain readable so an older module lock can be reproduced.
MACHINE_CODECS = {
    "create_processing": ("native", "create:mixing", "legacy_create_union", "legacy_wrapped"),
    "charging": ("items", "createaddition:charging", "item_tag_union", "fields_f64"),
    "energising": ("items", "create_new_age:energising", "item_tag_union", "fields_f32"),
}


def selected_machine_codec(rules):
    """Reject ambiguous transitional flags and bind a mode to its released family."""
    if "codec" not in rules:
        return None
    name = rules["codec"]
    if not isinstance(name, str) or name not in MACHINE_CODECS or {"ingredient", "result"} & rules.keys():
        raise ValueError("expected one reviewed machine codec")
    loader, family, ingredient, result = MACHINE_CODECS[name]
    kinds = rules["types"]
    if rules["loader"] != loader or family not in kinds or loader == "items" and kinds != [family]:
        raise ValueError("machine codec does not match the released recipe family")
    return name, family, ingredient, result


_STRING = "Ljava/lang/String;"
_SUPPLIER = "Ljava/util/function/Supplier;"
_COOKING = "net/minecraft/world/item/crafting/SimpleCookingSerializer"
_FORGE = "net/minecraftforge/registries/DeferredRegister"
_NEO = "net/neoforged/neoforge/registries/DeferredRegister"
_SERIALIZER = "net/minecraft/world/item/crafting/RecipeSerializer"
_FABRIC_SERIALIZER = "net/minecraft/class_1865"
_ID = "net/minecraft/class_2960"


def recipe_serializer_source(methods, rule, family):
    """Trace a registered literal name and an unmodified serializer supplier, not data absence."""
    from port_factories import straight

    owner, field, serializer, recipe = (rule[k] for k in ("owner", "field", "serializer", "recipe"))
    namespace, name = family.split(":")
    code = methods.get((owner, "<clinit>", "()V"), [])
    error = ValueError(f"{family}: unverified machine serializer {owner}.{field}")
    puts = [i for i, op in enumerate(code) if op[:3] == ("PUTSTATIC", owner, field)]
    if not code or not straight(code) or code[0] != ("STATIC",) or code[-1] != ("RETURN",) or len(puts) != 1:
        raise error
    at, = puts
    if at < 4 or code[at - 3] != ("STRING", name):
        raise error
    handle, register = code[at - 2:at]
    if handle[:4] != ("LAMBDA", "get", "()" + _SUPPLIER, "STATIC") or len(handle) != 7:
        raise error
    allocation = methods.get(handle[4:], [])
    if (len(allocation) not in (6, 7) or allocation[:3] != [("STATIC",), ("NEW", serializer), ("DUP",)]
            or allocation[-1] != ("ARETURN",) or not straight(allocation)):
        raise error
    inner = allocation[3]
    if (len(inner) != 7 or inner[0] != "LAMBDA" or inner[3:6] != ("CONSTRUCTOR", recipe, "<init>")
            or not re.fullmatch(r"[(][)]L[^;]+;", inner[2])):
        raise error

    if register[:3] in {("INVOKEVIRTUAL", _FORGE, "register"), ("INVOKEVIRTUAL", _NEO, "register")}:
        registrar = register[1]
        holder = ("Lnet/minecraftforge/registries/RegistryObject;" if registrar == _FORGE
                  else "Lnet/neoforged/neoforge/registries/DeferredHolder;")
        registry = "Lnet/minecraft/resources/ResourceKey;"
        anchor = code[at - 4]
        if (handle[6] != f"()L{_SERIALIZER};" or code[at][3] != holder
                or register[3] != f"({_STRING}{_SUPPLIER}){holder}"
                or anchor[:2] != ("GETSTATIC", owner) or anchor[3] != f"L{registrar};"):
            raise error
        earlier = [i for i, op in enumerate(code) if op == ("PUTSTATIC", *anchor[1:])]
        if len(earlier) != 1 or not 4 <= earlier[0] < at - 4:
            raise error
        begin = earlier[0]
        registry_keys = {"RECIPE_SERIALIZER"}
        if registrar == _FORGE:
            registry_keys.add("f_256764_")  # Forge 1.20.x SRG RecipeSerializer root.
        first, second, third = code[begin - 3:begin]
        if (first[:2] != ("GETSTATIC", "net/minecraft/core/registries/Registries")
                or first[2] not in registry_keys or first[3] != registry or second != ("STRING", namespace)
                or third != ("INVOKESTATIC", registrar, "create", f"({registry}{_STRING})L{registrar};")):
            raise error
    elif register[0] == "INVOKESTATIC":
        if not fabric_serializer_source(methods, code[at][1:], register[1:], handle[6], namespace):
            raise error
    else:
        raise error

    if len(allocation) == 6:
        if allocation[4] != ("INVOKESPECIAL", serializer, "<init>", f"({inner[2][2:]})V"):
            raise error
        return {}
    # A literal positive default paid cooking duration is the one extra argument this codec consumes.
    if (serializer != _COOKING or inner[2] != f"()L{_COOKING}$CookieBaker;"
            or allocation[4][0] != "INT" or not 1 <= int(allocation[4][1]) <= 72_000
            or allocation[5] != ("INVOKESPECIAL", serializer, "<init>", f"({inner[2][2:]}I)V")):
        raise error
    return {"default_ticks": int(allocation[4][1])}


def fabric_serializer_source(methods, field, factory, return_type, namespace):
    """Verify the common Fabric wrapper which stores the ID and supplier result before register()."""
    owner, _, held = field
    if not re.fullmatch(r"L[^;]+;", held) or return_type != f"()L{_FABRIC_SERIALIZER};":
        return False
    wrapper = held[1:-1]
    ident, serialized = f"L{_ID};", f"L{_FABRIC_SERIALIZER};"
    ctor = f"({ident}{_SUPPLIER})V"
    create = methods.get(factory, ())
    if (factory[0] != owner or factory[2] != f"({_STRING}{_SUPPLIER}){held}" or len(create) != 8
            or create[:4] != [("STATIC",), ("NEW", wrapper), ("DUP",), ("LOAD", "0")]
            or create[4][0] != "INVOKESTATIC" or create[4][3] != f"({_STRING}){ident}"
            or create[5:] != [("LOAD", "1"), ("INVOKESPECIAL", wrapper, "<init>", ctor), ("ARETURN",)]):
        return False
    key = methods.get(create[4][1:], ())
    if key != [("STATIC",), ("NEW", _ID), ("DUP",), ("STRING", namespace), ("LOAD", "0"),
               ("INVOKESPECIAL", _ID, "<init>", f"({_STRING}{_STRING})V"), ("ARETURN",)]:
        return False
    constructor = methods.get((wrapper, "<init>", ctor), ())
    if (len(constructor) < 12 or constructor[:5] != [
            ("INSTANCE",), ("LOAD", "0"), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V"),
            ("LOAD", "0"), ("LOAD", "1")] or constructor[6:10] != [
            ("LOAD", "0"), ("LOAD", "2"), ("INVOKEINTERFACE", "java/util/function/Supplier", "get", "()Ljava/lang/Object;"),
            ("CHECKCAST", _FABRIC_SERIALIZER)]):
        return False
    key_field, serializer = constructor[5], constructor[10]
    for field_op, dtype in ((key_field, ident), (serializer, serialized)):
        if field_op[:2] != ("PUTFIELD", wrapper) or field_op[3] != dtype or constructor.count(field_op) != 1:
            return False
    if (constructor[-1] != ("RETURN",) or any(op[0].startswith(("IF", "GOTO")) for op in constructor)
            or any(op[0] == "PUTFIELD" and op[1:3] in {key_field[1:3], serializer[1:3]} for op in constructor[11:])):
        return False
    reg = methods.get((wrapper, "register", "()V"), ())
    registry = "Lnet/minecraft/class_2378;"
    expected = [("GETSTATIC", "net/minecraft/class_7923", "field_41189", registry),
                ("LOAD", "0"), ("GETFIELD", *key_field[1:]), ("LOAD", "0"), ("GETFIELD", *serializer[1:]),
                ("INVOKESTATIC", registry[1:-1], "method_10230", f"({registry}{ident}Ljava/lang/Object;)Ljava/lang/Object;"),
                ("POP",)]
    declared = methods.get((owner, "register", "()V"), ())
    bound = [("GETSTATIC", *field), ("INVOKEVIRTUAL", wrapper, "register", "()V")]
    return any(reg[i:i + len(expected)] == expected for i in range(len(reg))) and any(
        declared[i:i + 2] == bound for i in range(len(declared))
    )


def machine_registration_shape(registration):
    if (not isinstance(registration, dict) or registration.keys() != {"owner", "field", "serializer", "recipe"}
            or not all(isinstance(registration[k], str) and re.fullmatch(r"[\w$/]+", registration[k], re.ASCII)
                       for k in registration)
            or "/" in registration["field"]):
        raise ValueError("expected a reviewed machine serializer declaration")


def registered_machine_serializer(release, registration, family):
    from port_factory_receivers import ClassIndex

    machine_registration_shape(registration)
    with zipfile.ZipFile(release.source_path) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"})
        owner = registration["owner"]
        index.add([owner])
        tables = index.tables["--tables"]
        initializer = tables.get((owner, "<clinit>", "()V"), ())
        candidates = [initializer[i-1] for i, op in enumerate(initializer) if i > 0
                      and op[:3] == ("PUTSTATIC", owner, registration["field"])]
        if len(candidates) == 1 and candidates[0][0] == "INVOKESTATIC":
            create = tables.get(candidates[0][1:], ())
            if len(create) == 8 and create[1][0] == "NEW" and create[4][0] == "INVOKESTATIC":
                index.add([create[1][1], create[4][1]])
        return recipe_serializer_source(tables, registration, family)


def machine_recipe_policy(release, rules):
    """Only declared recipe families get the native reload adapter."""
    return machine_family_policy(release, rules, allow_profiles=True)


def machine_family_policy(release, rules, *, allow_profiles=False):
    return _machine_family_policy(release, rules, allow_profiles=allow_profiles, evidence=None)


def _machine_family_policy(release, rules, *, allow_profiles=False, evidence):
    keys = {"codec", "ingredient", "result", "rust_module", "book", "loader", "return_generation",
            "types", "file_policy", "registration"}
    if allow_profiles:
        keys |= {"fluid_recipes", "profiles", "native_result_binding", "native_envelope_bindings"}
    if (not isinstance(rules, dict) or set(rules) - keys
            or not {"rust_module", "book", "loader", "return_generation", "types"} <= rules.keys()
            or "ingredient" in rules and rules["ingredient"] not in ("item_tag_union", "legacy_create_union")
            or "result" in rules and rules["result"] not in ("legacy_wrapped", "fields_f64", "fields_f32")
            or rules["loader"] not in ("items", "native", "typed_items", "legacy_json")
            or type(rules["return_generation"]) is not bool
            or not isinstance(rules["rust_module"], str)
            or not re.fullmatch(r"[a-z][a-z0-9_]{0,63}", rules["rust_module"], re.ASCII)
            or not isinstance(rules["book"], str)
            or not re.fullmatch(r"[A-Z][A-Za-z0-9]{0,63}", rules["book"], re.ASCII)):
        raise ValueError("expected a reviewed native machine recipe loader")
    kinds = rules["types"]
    if (not isinstance(kinds, list) or not 1 <= len(kinds) <= 24
            or not all(isinstance(t, str) and re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", t) for t in kinds)
            or len(set(kinds)) != len(kinds)):
        raise ValueError("expected distinct exact Java recipe families")
    codec = selected_machine_codec(rules)
    if "native_result_binding" in rules and (rules["native_result_binding"] is not True or not codec):
        raise ValueError("native result binding requires one reviewed machine codec")
    if "file_policy" in rules and (not codec or rules["file_policy"] != (
            "exclude_manual_only" if codec[0] == "create_processing" else "all")):
        raise ValueError("resource policy does not match the reviewed machine codec")
    # All named profiles use the same immutable selection of actual recipe
    # rows for this analysis. Keep original order for the first refused
    # condition, including rows with canonical alias/other source issues.
    if evidence is None:
        rows = tuple((name, value) for name, (value, _) in resource_items(release.data, "recipe")
                     if isinstance(value, dict) and isinstance(value.get("type"), str))
        evidence = rows, frozenset(value["type"] for name, value in rows if name not in release.issues)
    rows, observed = evidence
    found = set(observed)  # serializer registration can add only to this profile
    if codec:
        # These codecs consume the actual merged resource again at every generation. Do not
        # emit a working-looking next-release adapter for a rule its native reader cannot model.
        # Per-world tag contents are purposely not evaluated by the offline importer.
        for name, value in rows:
            if value["type"] in kinds and condition_fields(value):
                try:
                    bind(predicate(value, live_tags=True), {})
                except ValueError as error:
                    raise ValueError(f"{name}: unsupported machine recipe condition: {error}") from error
    typed = rules["loader"] in ("typed_items", "legacy_json")
    if typed and (len(kinds) != 1 or {"codec", "ingredient", "result"} & rules.keys()):
        raise ValueError("typed machine book requires one exact family with its own decoder")
    annotated = dict(rules)
    if "registration" in rules:
        if not typed:
            raise ValueError("registered machine serializer requires a typed loader")
        annotated["evidence"] = registered_machine_serializer(release, rules["registration"], kinds[0])
        found.add(kinds[0])
    if missing := set(kinds) - found:
        raise ValueError(f"machine recipe family missing in pinned release: {min(missing)}")
    if "profiles" in rules:
        profiles = rules["profiles"]
        if (not isinstance(profiles, dict) or not 1 <= len(profiles) <= 8
                or any(not isinstance(name, str) or not re.fullmatch(r"[a-z][a-z0-9_]{0,63}", name, re.ASCII)
                       or name in ("crate", "self", "super", "mod", "type", "use") for name in profiles)):
            raise ValueError("expected bounded named machine book profiles")
        annotated["profiles"] = {name: _machine_family_policy(release, policy, evidence=evidence)
                                 for name, policy in sorted(profiles.items())}
    if "native_envelope_bindings" in annotated:
        tuple(machine_native_envelope_specs(annotated))
    return annotated


def machine_fluid_resources(release, rules):
    """Generate source-owned native datapack inputs for the installed basin, spout or burner."""
    if "fluid_recipes" not in rules:
        return {}
    policy = rules["fluid_recipes"]
    allowed = BASIN_TYPES | {"create:filling", "createaddition:liquid_burning"}
    if (not isinstance(policy, dict) or not {"namespace", "serializers", "conditions"} <= policy.keys()
            <= {"namespace", "serializers", "conditions", "exclude_prefix"}
            or not isinstance(policy["namespace"], str) or not re.fullmatch("[a-z0-9_.-]+", policy["namespace"])
            or ("exclude_prefix" in policy and not (isinstance(policy["exclude_prefix"], str)
                and re.fullmatch(r"[a-z0-9_-]+(?:/[a-z0-9_-]+)*/", policy["exclude_prefix"])))
            or not isinstance(policy["serializers"], list) or not policy["serializers"]
            or not all(isinstance(k, str) and k in allowed for k in policy["serializers"])
            or len(set(policy["serializers"])) != len(policy["serializers"])
            or policy["conditions"] not in ("unconditional", "preserve")):
        raise ValueError("expected an exact namespace, supported fluid consumers and loader condition policy")
    resources, represented = {}, set()
    namespace, kinds = policy["namespace"], set(policy["serializers"])
    for name, (value, source) in resource_items(release.data, "recipe", namespace=namespace, ordered=True):
        if not isinstance(value, dict):
            continue
        kind = value.get("type")
        if not isinstance(kind, str) or kind not in kinds:
            continue
        prefix = policy.get("exclude_prefix")
        if prefix and name.startswith(f"{namespace}/recipe/{prefix}"):
            continue  # Reviewed release resources only, never a native lookup filter.
        fields = condition_fields(value)
        if fields and policy["conditions"] == "unconditional":
            continue
        if fields:
            try:
                bind(predicate(value, live_tags=True), {})
            except ValueError as error:
                raise ValueError(f"{name}: unsupported machine recipe condition: {error}") from error
        conditions = {k: v for k, v in value.items() if k in fields}
        if name in release.issues:
            raise ValueError(f"{name}: {release.issues[name]}")
        # Ordinary basin recipes without fluids are not part of this rule.
        if kind in BASIN_TYPES and not any(isinstance(v, dict) and (
                v.keys() & {"amount", "fluid", "fluids", "fluidTag"} or isinstance(v.get("type"), str) and v["type"] in NEO_FLUID_INPUTS)
                for v in value.get("ingredients", [])):
            continue
        target = target_recipe({k: v for k, v in value.items() if k not in CONDITIONS},
                               inline_bucket=release.inline_bucket) | conditions
        # Already-native release inputs need no textual churn. Conversions (for example
        # an omitted 1,000 mB default) go through the same normalized writer as other recipes.
        raw = source if target == value else (json.dumps(target, indent=2, ensure_ascii=False) + "\n").encode()
        resources["resources/data/" + name] = raw
        represented.add(kind)
    if missing := kinds - represented:
        raise ValueError(f"no {namespace} sized-fluid recipes for {min(missing)} in the pinned release")
    return resources


def machine_ingredient_module(mode):
    """Render native item/tag dispatch with the reviewed port's compatibility rules."""
    if mode is None:
        return ""
    strict = mode == "item_tag_union"
    if not strict and mode != "legacy_create_union":
        raise ValueError("unknown machine ingredient mode")
    accumulator = "Vec<String>" if strict else "std::collections::HashSet<String>"
    returns = " -> Option<()>" if strict else ""
    normalize = "item.to_owned()" if strict else "canonical_item_id(item)"
    store = "items.push" if strict else "items.insert"
    checked = "?" if strict else ""
    done = "return Some(());" if strict else "return;"
    string_case = "" if strict else '''    if let Some(id) = value.as_str() {
        if let Some(tag) = id.strip_prefix('#') {
            items.extend(tags(tag));
        } else {
            items.insert(canonical_item_id(id));
        }
        return;
    }
'''
    if strict:
        tail = """    items.extend(tags(value.get("tag")?.as_str()?));
    Some(())
"""
        wrappers = """pub(crate) fn ingredient_items(
    value: &serde_json::Value,
    tags: &mut impl FnMut(&str) -> Vec<String>,
) -> Option<Vec<String>> {
    let mut items = Vec::new();
    append_ingredient(value, tags, &mut items)?;
    Some(items)
}

"""
        visibility = ""
    else:
        tail = """    if let Some(tag) = value.get("tag").and_then(serde_json::Value::as_str) {
        items.extend(tags(tag));
    }
"""
        wrappers = """pub(crate) fn canonical_item_id(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

"""
        visibility = "pub(crate) "
    return f"""
{wrappers}{visibility}fn append_ingredient(
    value: &serde_json::Value,
    tags: &mut impl FnMut(&str) -> Vec<String>,
    items: &mut {accumulator},
){returns} {{
{string_case}    if let Some(list) = value.as_array() {{
        for entry in list {{
            append_ingredient(entry, tags, items){checked};
        }}
        {done}
    }}
    if let Some(item) = value.get("item").and_then(serde_json::Value::as_str) {{
        {store}({normalize});
        {done}
    }}
{tail}}}
"""


def machine_result_module(mode):
    """Decode released result fields; native books still enforce stack and chance laws."""
    if mode is None:
        return ""
    if mode == "legacy_wrapped":
        return '''
#[derive(Clone, serde::Deserialize)]
#[serde(from = "RawResultStack")]
pub(crate) struct ResultStack {
    pub(crate) id: String,
    pub(crate) count: i32,
    pub(crate) components: Option<serde_json::Value>,
    pub(crate) chance: f32,
    pub(crate) amount: Option<u32>,
}

#[derive(serde::Deserialize)]
struct RawResultStack {
    #[serde(flatten)]
    identity: ResultIdentity,
    #[serde(default = "certain")]
    chance: f32,
    amount: Option<u32>,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum ResultIdentity {
    Flat(ResultItem),
    Wrapped { item: ResultItem },
}

#[derive(serde::Deserialize)]
struct ResultItem {
    id: String,
    #[serde(default = "one")]
    count: i32,
    #[serde(default)]
    components: Option<serde_json::Value>,
}

impl From<RawResultStack> for ResultStack {
    fn from(raw: RawResultStack) -> Self {
        let item = match raw.identity {
            ResultIdentity::Flat(item) | ResultIdentity::Wrapped { item } => item,
        };
        Self {
            id: item.id,
            count: item.count,
            components: item.components,
            chance: raw.chance,
            amount: raw.amount,
        }
    }
}

const fn certain() -> f32 {
    1.0
}

const fn one() -> i32 {
    1
}
'''
    if mode not in ("fields_f64", "fields_f32"):
        raise ValueError("unknown machine result field mode")
    rust_width = mode.removeprefix("fields_")
    width = " as f32" if rust_width == "f32" else ""
    return f'''
pub(crate) fn result_fields(value: &serde_json::Value) -> Option<(&str, i32, {rust_width})> {{
    let id = value.get("id")?.as_str()?;
    let count = match value.get("count") {{
        Some(value) => i32::try_from(value.as_i64()?).ok()?,
        None => 1,
    }};
    let chance = match value.get("chance") {{
        Some(value) => value.as_f64()?{width},
        None => 1.0,
    }};
    Some((id, count, chance))
}}
'''


def machine_envelope_module(codec, family):
    if codec == "create_processing":
        return '''
#[derive(serde::Deserialize)]
pub(crate) struct AssemblyDefinition {
    pub(crate) ingredient: serde_json::Value,
    pub(crate) transitional_item: ResultStack,
    #[serde(default = "one")]
    pub(crate) loops: i32,
    pub(crate) sequence: Vec<AssemblyStage>,
    pub(crate) results: Vec<ResultStack>,
}

#[derive(serde::Deserialize)]
pub(crate) struct AssemblyStage {
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) ingredients: Vec<serde_json::Value>,
    #[serde(default)]
    pub(crate) keep_held_item: bool,
    #[serde(default)]
    pub(crate) processing_time: i32,
    #[serde(flatten)]
    pub(crate) parameters: serde_json::Map<String, serde_json::Value>,
}

#[derive(serde::Deserialize)]
pub(crate) struct RawRecipe {
    #[serde(flatten)]
    pub(crate) conditions: moddedmc_recipe_conditions::Fields,
    #[serde(rename = "type")]
    pub(crate) recipe_type: String,
    #[serde(default)]
    pub(crate) ingredients: Vec<serde_json::Value>,
    pub(crate) ingredient: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) results: Vec<ResultStack>,
    pub(crate) result: Option<ResultStack>,
    #[serde(default, rename = "processing_time")]
    pub(crate) duration: i32,
    #[serde(alias = "heatRequirement")]
    pub(crate) heat_requirement: Option<String>,
    #[serde(default)]
    pub(crate) keep_held_item: bool,
    #[serde(default)]
    pub(crate) wear_held_item: bool,
}

impl RawRecipe {
    pub(crate) fn is_tag_input(&self) -> bool {
        self.single_input().is_some_and(|input| {
            input.as_str().is_some_and(|id| id.starts_with('#')) || input.get("tag").is_some()
        })
    }

    pub(crate) fn single_input(&self) -> Option<&serde_json::Value> {
        moddedmc_api::resources::single_recipe_input(&self.ingredients, self.ingredient.as_ref())
    }
}
'''
    charging = codec == "charging"
    energy = ('i32::try_from(self.raw.get("energy")?.as_i64()?).ok()' if charging else
              'match self.raw.get("energy_needed") {\n'
              '            Some(value) => i32::try_from(value.as_i64()?).ok(),\n'
              '            None => Some(0),\n'
              '        }')
    rate = '''
    pub(crate) fn charge_rate(&self) -> Option<i32> {
        i32::try_from(self.raw.get("max_charge_rate")?.as_i64()?).ok()
    }
''' if charging else ""
    cap = 16 if charging else 4
    return f'''
pub(crate) struct RecipeEnvelope<'a> {{
    raw: &'a serde_json::Value,
}}

impl<'a> RecipeEnvelope<'a> {{
    pub(crate) fn decode(raw: &'a serde_json::Value) -> Option<Self> {{
        (raw.get("type")?.as_str()? == "{family}"
            && moddedmc_recipe_conditions::enabled(raw))
        .then_some(Self {{ raw }})
    }}

    // Create already matched this processor's registered type; a stage contains its own
    // processor parameters rather than the outer recipe envelope.
    pub(crate) fn assembly(stage: &'a serde_json::Value) -> Option<Self> {{
        let raw = stage.get("parameters")?;
        raw.is_object().then_some(Self {{ raw }})
    }}

    pub(crate) fn energy(&self) -> Option<i32> {{
        {energy}
    }}
{rate}
    pub(crate) fn input(&self) -> Option<&'a serde_json::Value> {{
        moddedmc_api::resources::single_recipe_input(self.raw.get("ingredients")?.as_array()?, None)
    }}

    pub(crate) fn results(&self) -> Option<&'a [serde_json::Value]> {{
        let results = self.raw.get("results")?.as_array()?.as_slice();
        moddedmc_api::resources::bounded_recipe_results(results, {cap})
    }}
}}
'''


def machine_codec_module(rules):
    if selected := selected_machine_codec(rules):
        codec, family, ingredient, result = selected
        if ingredient == "legacy_create_union":
            operand = """
pub(crate) use moddedmc_processing_ingredients::{
    append_legacy_processing as append_ingredient, legacy_processing_id as canonical_item_id,
};
"""
            ordinary_input = """|raw, tags| {
            let mut ids = std::collections::HashSet::new();
            append_ingredient(raw, tags, &mut ids);
            Some(ids.into_iter().collect())
        }"""
        else:
            operand = """
pub(crate) use moddedmc_processing_ingredients::strict_item_tag_union as ingredient_items;
"""
            ordinary_input = "ingredient_items"
        if result == "fields_f64":
            result_module = """
pub(crate) use moddedmc_processing_results::result_fields;
"""
        elif result == "fields_f32":
            result_module = """
pub(crate) fn result_fields(value: &serde_json::Value) -> Option<(&str, i32, f32)> {
    let (id, count, chance) = moddedmc_processing_results::result_fields(value)?;
    Some((id, count, chance as f32))
}
"""
        else:
            result_module = machine_result_module(result)
        template = f"""
pub(crate) use moddedmc_processing_results::{{
    item_template as result_template, roll_processing_count,
}};

pub(crate) fn recipe_input(
    raw: &serde_json::Value,
    tags: &mut impl FnMut(&str) -> Vec<String>,
) -> Option<moddedmc_processing_ingredients::RecipeInput> {{
    moddedmc_processing_ingredients::RecipeInput::compile(
        raw,
        tags,
        {ordinary_input},
        |source, stacks| {{
            moddedmc_processing_results::predicate_stack(source, |bytes| {{
                Some(stacks.info(bytes)?.count)
            }})
        }},
        moddedmc_processing_results::predicate_component,
    )
}}
"""
        return operand + result_module + machine_envelope_module(codec, family) + template
    return machine_ingredient_module(rules.get("ingredient")) + machine_result_module(rules.get("result"))


def machine_book_module(rules, *, legacy_call="legacy_json_book"):
    module, book = rules["rust_module"], rules["book"]
    ready = f"(u64, Arc<{book}>)" if rules["return_generation"] else f"Arc<{book}>"
    if rules["loader"] == "typed_items":
        loader = f"""|resources| {{
        resources.item_recipe_book::<{book}>(|book, id, bytes, tags, valid| {{
            let _ = book.add(id, bytes, tags, valid);
        }})
    }}"""
    elif rules["loader"] == "legacy_json":
        loader = f"""|resources| {{
        {legacy_call}(resources, crate::{module}::add_recipe)
    }}"""
    elif rules["loader"] == "items" and rules.get("file_policy") == "all":
        loader = f"""|resources| {{
        resources.item_recipe_book_filtered::<{book}>(
            |_| true,
            |book, id, bytes, tags, valid| {{
                let _ = book.add(id, bytes, tags, valid);
            }},
        )
    }}"""
    elif rules["loader"] == "items":
        loader = f"""|resources| {{
        resources.item_recipe_book::<{book}>(|book, id, bytes, tags, valid| {{
            let _ = book.add(id, bytes, tags, valid);
        }})
    }}"""
    elif rules.get("file_policy") == "exclude_manual_only":
        loader = f"""|resources| {{
        crate::{module}::load(resources, |id| !id.ends_with("_manual_only.json"))
    }}"""
    else:
        loader = f"crate::{module}::load"
    call = f"CACHE.current(resources, {loader})"
    body = call if rules["return_generation"] else f"let (_, book) = {call}?;\n    Some(book)"
    typed = rules["loader"] in ("typed_items", "legacy_json")
    fields = f"\npub(crate) const RECIPE_TYPE: &str = {json.dumps(rules['types'][0])};\n" if typed else ""
    if ticks := rules.get("evidence", {}).get("default_ticks"):
        fields += f"pub(crate) const DEFAULT_TICKS: u32 = {ticks};\n"
    return f"""use std::sync::Arc;

use moddedmc_api::resources::{{RecipeCache, Resources}};

use crate::{module}::{book};

static CACHE: RecipeCache<{book}> = RecipeCache::new();
{fields}
pub(crate) fn current(resources: Resources) -> Option<{ready}> {{
    {body}
}}
{machine_codec_module(rules)}"""


def machine_native_result_binding(rules):
    """Render the native result admission already owned by the selected codec.

    This does not infer Java output limits or validate the host inventory. It
    binds the existing native parser's exact distinctions; callers still own
    chance handling, registry validation, rolling and all payment.
    """
    selected = selected_machine_codec(rules)
    if rules.get("native_result_binding") is not True or not selected:
        raise ValueError("native result binding requires one reviewed machine codec")
    codec = selected[0]
    if codec == "create_processing":
        # The original serde envelope still chooses a flat/wrapped identity.
        # Amount is a fluid field, and chance is the caller's responsibility.
        return """
impl ResultStack {
    pub(crate) fn into_nbt_with_components(self) -> Option<fastnbt::Value> {
        if !(1..=99).contains(&self.count) || self.amount.is_some() {
            return None;
        }
        let stack = result_template(&self.id, self.components.as_ref())?;
        moddedmc_processing_results::counted_stack(stack, self.count).map(fastnbt::Value::Compound)
    }
}
"""
    # The two flat codecs use the already generated structural result_fields
    # wrapper. Keep the original width, admitted extra fields, and chance domain.
    if codec == "charging":
        signature = "pub(crate) fn decode_item_result(raw: &serde_json::Value) -> Option<(Vec<u8>, f64)>"
        invalid = """!(1..=64).contains(&count)
        || !(0.0..=1.0).contains(&chance)
        || raw
            .as_object()?
            .keys()
            .any(|key| !matches!(key.as_str(), "id" | "count" | "chance" | "components"))
    """
        result = """(
        moddedmc_processing_results::stack_bytes(stack, count)?,
        chance,
    )"""
    elif codec == "energising":
        signature = """pub(crate) fn decode_item_result(
    raw: &serde_json::Value,
) -> Option<(moddedmc_processing_results::ItemTemplate, i32, f32)>"""
        invalid = "!(1..=99).contains(&count) || !chance.is_finite() || chance <= 0."
        result = "(stack, count, chance)"
    else:
        raise ValueError("unsupported native result binding codec")
    brace_gap = "" if invalid.endswith("\n    ") else " "
    return f"""
{signature} {{
    let (id, count, chance) = result_fields(raw)?;
    if {invalid}{brace_gap}{{
        return None;
    }}
    let stack = result_template(id, raw.get("components"))?;
    Some({result})
}}
"""


def render_locked_machine_result_binding(old, before, after):
    """Render one binding from the exact prior verified machine code, not an archive."""
    if (not isinstance(before, dict) or not isinstance(after, dict)
            or "native_result_binding" in before or after.get("native_result_binding") is not True
            or json.dumps(before, sort_keys=True) != json.dumps(
                {k: v for k, v in after.items() if k != "native_result_binding"}, sort_keys=True)
            or not selected_machine_codec(before)):
        raise ValueError("native result binding must only add the reviewed binding to a prior codec")
    profiles = before.get("profiles", {})
    if not isinstance(profiles, dict):
        raise ValueError("unsupported retained machine profile")
    # A raw policy is sufficient for these three previously compiled codecs.
    # A registered serializer or extracted evidence would need the original
    # archive again; do not infer a registered constructor or its default.
    if ({"registration", "evidence"} & before.keys()
            or any(not isinstance(rule, dict)
                   or {"registration", "evidence", "native_result_binding", "profiles"} & rule.keys()
                   for rule in profiles.values())):
        raise ValueError("retained machine binding requires a policy-only prior module")
    if machine_recipe_module(before) != old:
        raise ValueError("cannot reproduce exact protected prior machine code")
    result = machine_recipe_module(after)
    if result == old or not result.startswith(old):
        raise ValueError("retained machine result binding must preserve the old output prefix")
    return result


# Native structural parsers, not inferences about the Java serializer. Select
# only already admitted, singleton machine families and keep their book/cache.
_NATIVE_ENVELOPES = {
    "enabled_single_pair": "typed_items",
    "legacy_single_fluid_result": "legacy_json",
    "legacy_printing_single": "legacy_json",
    "typed_cooking": "typed_items",
}


def machine_native_envelope_specs(rules):
    bindings = rules["native_envelope_bindings"]
    profiles = rules.get("profiles", {})
    if (not isinstance(bindings, dict) or not 1 <= len(bindings) <= len(_NATIVE_ENVELOPES)
            or not isinstance(profiles, dict) or "root" in profiles):
        raise ValueError("expected bounded native machine envelope bindings")
    if any(not isinstance(name, str) for name in bindings):
        raise ValueError("expected named native machine envelope bindings")
    seen = set()
    for name, binding in sorted(bindings.items()):
        if (name != "root" and name not in profiles or not isinstance(binding, dict)
                or not isinstance(binding.get("mode"), str) or binding["mode"] not in _NATIVE_ENVELOPES):
            raise ValueError("unknown native machine envelope binding")
        mode = binding["mode"]
        family = rules if name == "root" else profiles[name]
        if (mode in seen or not isinstance(family, dict) or family.get("loader") != _NATIVE_ENVELOPES[mode]
                or not isinstance(family.get("types"), list) or len(family["types"]) != 1
                or not isinstance(family["types"][0], str)
                or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", family["types"][0])
                or any(key in family for key in ("codec", "ingredient", "result"))):
            raise ValueError("native envelope must select one distinct prior typed machine family")
        seen.add(mode)
        expected = {"mode", "fluid"} if mode == "legacy_single_fluid_result" else {"mode"}
        if binding.keys() != expected:
            raise ValueError("unexpected native machine envelope operands")
        if mode == "legacy_single_fluid_result" and (
                not isinstance(binding["fluid"], str)
                or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", binding["fluid"])
                or binding["fluid"].split(":")[0] != family["types"][0].split(":")[0]):
            raise ValueError("native fluid envelope requires its exact owned fluid")
        if mode == "typed_cooking":
            registration = family.get("registration")
            machine_registration_shape(registration)
            ticks = family.get("evidence", {}).get("default_ticks")
            if registration["serializer"] != _COOKING or type(ticks) is not int or not 1 <= ticks <= 72_000:
                raise ValueError("typed cooking requires the verified prior literal default")
        yield name, mode, binding


def machine_native_envelope_module(rules):
    output = "\nuse serde_json::Value as NativeRecipeValue;\n"
    for name, mode, binding in machine_native_envelope_specs(rules):
        family_ref = "" if name == "root" else name + "::"
        kind = family_ref + "RECIPE_TYPE"
        if mode == "enabled_single_pair":
            output += '''
pub(crate) fn native_enabled_single_pair(
    raw: &NativeRecipeValue,
) -> Option<(&NativeRecipeValue, &NativeRecipeValue)> {
    if raw.get("type")?.as_str()? != @TYPE@
        || !moddedmc_recipe_conditions::enabled(raw)
    {
        return None;
    }
    let [ingredient] = raw.get("ingredients")?.as_array()?.as_slice() else {
        return None;
    };
    let [result] = raw.get("results")?.as_array()?.as_slice() else {
        return None;
    };
    Some((ingredient, result))
}
'''.replace("@TYPE@", kind)
        elif mode == "legacy_single_fluid_result":
            output += '''
pub(crate) struct NativeLegacyFluidRecipe<'a> {
    pub(crate) input: &'a NativeRecipeValue,
    pub(crate) droplets: u64,
    raw: &'a NativeRecipeValue,
}

impl NativeLegacyFluidRecipe<'_> {
    pub(crate) fn duration(&self) -> Option<i32> {
        match self.raw.get("processingTime") {
            Some(value) => i32::try_from(value.as_u64()?).ok(),
            None => Some(0),
        }
    }
}

pub(crate) fn native_legacy_fluid_recipe(
    raw: &NativeRecipeValue,
) -> Option<NativeLegacyFluidRecipe<'_>> {
    if raw.get("type")?.as_str()? != @TYPE@
        || raw.get("fabric:load_conditions").is_some()
    {
        return None;
    }
    let [input] = raw.get("ingredients")?.as_array()?.as_slice() else {
        return None;
    };
    let [result] = raw.get("results")?.as_array()?.as_slice() else {
        return None;
    };
    if result.get("fluid")?.as_str()? != @FLUID@
        || result.as_object()?.len() != 2
    {
        return None;
    }
    let droplets = result.get("amount")?.as_u64()?;
    Some(NativeLegacyFluidRecipe {
        input,
        droplets,
        raw,
    })
}
'''.replace("@TYPE@", kind).replace("@FLUID@", json.dumps(binding["fluid"]))
        elif mode == "legacy_printing_single":
            output += '''
pub(crate) fn native_legacy_nbt_empty(value: Option<&NativeRecipeValue>) -> bool {
    value.is_none_or(|value| {
        value.as_object().is_some_and(|obj| obj.is_empty())
            || value.as_str().is_some_and(|s| s.trim() == "{}")
    })
}

pub(crate) struct NativeLegacyPrinting<'a> {
    raw: &'a NativeRecipeValue,
}

impl<'a> NativeLegacyPrinting<'a> {
    pub(crate) fn ingredients(&self) -> Option<&'a [NativeRecipeValue]> {
        Some(self.raw.get("ingredients")?.as_array()?.as_slice())
    }

    pub(crate) fn result(&self) -> Option<(&'a str, i32)> {
        let [result] = self.raw.get("results")?.as_array()?.as_slice() else {
            return None;
        };
        if !native_legacy_nbt_empty(result.get("nbt")) || result.get("components").is_some() {
            return None;
        }
        let id = result.get("item")?.as_str()?;
        let count = match result.get("count") {
            Some(value) => i32::try_from(value.as_i64()?).ok()?,
            None => 1,
        };
        (1..=99).contains(&count).then_some((id, count))
    }
}

pub(crate) fn native_legacy_printing(raw: &NativeRecipeValue) -> Option<NativeLegacyPrinting<'_>> {
    if raw.get("type")?.as_str()? != @TYPE@
        || raw.get("fabric:load_conditions").is_some()
        || raw.get("neoforge:conditions").is_some()
        || raw.get("conditions").is_some()
    {
        return None;
    }
    Some(NativeLegacyPrinting { raw })
}
'''.replace("@TYPE@", kind)
        else:
            output += '''
pub(crate) struct NativeTypedCooking<'a> {
    raw: &'a NativeRecipeValue,
}

impl<'a> NativeTypedCooking<'a> {
    pub(crate) fn ingredient(&self) -> Option<&'a NativeRecipeValue> {
        self.raw.get("ingredient")
    }

    pub(crate) fn result(&self) -> Option<&'a NativeRecipeValue> {
        self.raw.get("result")
    }

    pub(crate) fn timing(&self) -> Option<(u32, f32)> {
        let ticks = match self.raw.get("cookingtime") {
            Some(value) => u32::try_from(value.as_i64()?).ok()?,
            None => @DEFAULT@,
        };
        let experience = match self.raw.get("experience") {
            Some(value) => value.as_f64()? as f32,
            None => 0.0,
        };
        experience.is_finite().then_some((ticks, experience))
    }
}

pub(crate) fn native_typed_cooking(raw: &NativeRecipeValue) -> Option<NativeTypedCooking<'_>> {
    (raw.get("type")?.as_str()? == @TYPE@).then_some(NativeTypedCooking { raw })
}
'''.replace("@TYPE@", kind).replace("@DEFAULT@", family_ref + "DEFAULT_TICKS")
    return output


def render_locked_native_machine_envelope_binding(old, before, after):
    """Add native-only structure to a protected prior compiled machine module.

    A registered cooking default is retained only from its exact prior code,
    never inferred from a Java name or supplied by the reviewed new policy.
    No archive, registration, resource or constructor validation is repeated.
    """
    key = "native_envelope_bindings"
    if (not isinstance(before, dict) or not isinstance(after, dict) or key in before or key not in after
            or json.dumps(before, sort_keys=True) != json.dumps(
                {k: v for k, v in after.items() if k != key}, sort_keys=True)):
        raise ValueError("native machine envelopes must only add bindings to the prior policy")
    profiles = before.get("profiles", {})
    if not isinstance(profiles, dict) or "root" in profiles:
        raise ValueError("unsupported retained machine profile")
    annotated = dict(before)
    annotated["profiles"] = {name: dict(rule) for name, rule in profiles.items()
                             if isinstance(rule, dict)}
    if annotated["profiles"].keys() != profiles.keys():
        raise ValueError("unsupported retained machine profile")
    # Only one explicitly reviewed root registered SimpleCookingSerializer is
    # eligible for its prior emitted literal. Other registered books must
    # reproduce without additional extracted operands.
    for name, family in [("root", annotated), *annotated["profiles"].items()]:
        if "evidence" in family or name != "root" and ("profiles" in family or key in family):
            raise ValueError("unsupported retained machine evidence")
        if "registration" not in family:
            continue
        registration = family["registration"]
        machine_registration_shape(registration)
        if registration["serializer"] == _COOKING:
            if name != "root" or family.get("loader") != "typed_items":
                raise ValueError("unsupported retained cooking serializer binding")
            matches = re.findall(rb"^pub\(crate\) const DEFAULT_TICKS: u32 = ([1-9][0-9]{0,4});$", old, re.M)
            if len(matches) != 1 or not 1 <= int(matches[0]) <= 72_000:
                raise ValueError("retained cooking default lacks one prior compiled literal")
            family["evidence"] = {"default_ticks": int(matches[0])}
    if machine_recipe_module(annotated) != old:
        raise ValueError("cannot reproduce exact protected prior machine code")
    result = machine_recipe_module(dict(annotated, **{key: after[key]}))
    if result == old or not result.startswith(old):
        raise ValueError("retained native machine envelopes must preserve the old output prefix")
    return result


def machine_recipe_module(rules):
    from textwrap import indent

    profiles = rules.get("profiles", {})
    output = "// Generated by scripts/port_recipes.py from the reviewed machine recipe family.\n"
    output += machine_book_module(rules)
    for name, profile in profiles.items():
        output += f"\npub(crate) mod {name} {{\n"
        output += indent(machine_book_module(profile, legacy_call="super::legacy_json_book"), "    ")
        output += "}\n"
    if any(rule["loader"] == "legacy_json" for rule in [rules, *profiles.values()]):
        output += """
fn legacy_json_book<T: Default>(
    resources: Resources,
    add: impl Fn(&mut T, &serde_json::Value),
) -> Option<T> {
    let mut paths = std::collections::BTreeMap::new();
    // Native singular recipe files override the same ID in an older Fabric datapack.
    for directory in ["recipes", "recipe"] {
        let prefix = format!("{directory}/");
        for path in resources.list(directory)? {
            let Some((namespace, rest)) = path.split_once(':') else {
                continue;
            };
            let Some(rest) = rest.strip_prefix(&prefix) else {
                continue;
            };
            paths.insert(format!("{namespace}:{rest}"), path);
        }
    }
    let mut book = T::default();
    for path in paths.into_values() {
        let Some(bytes) = resources.read(&path) else {
            continue;
        };
        if let Ok(raw) = serde_json::from_slice(&bytes) {
            add(&mut book, &raw);
        }
    }
    Some(book)
}
"""
    if "native_result_binding" in rules:
        output += machine_native_result_binding(rules)
    if "native_envelope_bindings" in rules:
        output += machine_native_envelope_module(rules)
    return output.encode()


def check_dependency_pin(path, expected_sha256):
    with path.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != expected_sha256:
            raise ValueError(f"{path.stem}: staged native package differs from the expected SHA-256")


def copy_dependency(path, staged, expected_sha256=None):
    if expected_sha256 is None:
        shutil.copyfile(path, staged)
        return
    # Hash what we copied, not the upstream pathname. A failed copy or pin
    # must never create a loadable entry in the trial's mods directory.
    with tempfile.TemporaryDirectory(prefix=".pin-", dir=staged.parent.parent) as tmp:
        copy = Path(tmp) / staged.name
        shutil.copyfile(path, copy)
        check_dependency_pin(copy, expected_sha256)
        native_manifest(copy)
        copy.replace(staged)


def stage_dependencies(paths, directory, package, *, native_pins=None):
    """Only explicitly supplied native packages may join the generated package."""
    dependencies = {}
    native_pins = native_pins or {}
    mods = directory / "mods"
    mods.mkdir()
    for path in paths:
        name = path.stem
        if path.suffix != ".mmc" or name in dependencies or name == package:
            raise ValueError(f"expected a distinct .mmc dependency, got {path}")
        staged = mods / path.name
        copy_dependency(path, staged, native_pins.get(name))
        dependency = Release(staged)
        native_manifest(staged)
        dependencies[name] = dependency
    if missing := native_pins.keys() - dependencies.keys():
        raise ValueError("missing staged native provider: " + ", ".join(sorted(missing)))
    return dependencies


def compare_package(path, expected, *, allow_extra=False):
    # Compare the bytes from the normalized release, including all random weights.
    with zipfile.ZipFile(path) as archive:
        names = [n[5:] for n in archive.namelist() if n.startswith("data/")]
        paths = set(names)
        if len(paths) != len(names) or expected.keys() - paths or (not allow_extra and paths - expected.keys()):
            raise ValueError(f"{path}: packaged resource list differs from selection")
        for name, raw in expected.items():
            if archive.read("data/" + name) != raw:
                raise ValueError(f"{path}: packaged data changed for {name}")


def resolve_conditions(release, selected, mods, basin_bucket, *, aliases=None):
    # Use a disposable release here. Native projects also emit a startup
    # predicate for every selected resource to honor a later pack change.
    decisions = {}
    if mods is None:
        return decisions
    for name in sorted(selected):
        value = release.data[name][0]
        if (name in release.issues or name.split("/")[1] != "recipe"
                or not isinstance(value, dict) or not condition_fields(value)):
            continue
        try:
            node = predicate(value)
            active = evaluate(bind(node, aliases) if aliases is not None else node, mods)
            decisions[name] = {"active": active, "conditions": {k: value[k] for k in sorted(value.keys() & CONDITIONS)}}
            if active:
                target = target_recipe({k: v for k, v in value.items() if k not in CONDITIONS}, basin_bucket,
                                       inline_bucket=release.inline_bucket)
                raw = (json.dumps(target, indent=2, ensure_ascii=False) + "\n").encode()
                _, release.converted[name] = decode(raw, name)
                release.data[name] = target, raw
        except ValueError as error:
            release.issues[name] = str(error)
    return decisions


def identical_recipes(release, tested, dependencies):
    overlaps = defaultdict(list)
    for package, dependency in dependencies.items():
        for (category, name), digest in dependency.hashes.items():
            if category == "data" and name.split("/")[1] == "recipe":
                overlaps[dependency.converted.get(name, digest)].append(f"{package}/{name}")
    duplicates = {}
    for name in tested:
        digest = release.converted.get(name, release.hashes["data", name])
        if digest in overlaps:
            duplicates[name] = overlaps[digest]
    return duplicates


def family_cases(port, dependencies, release, family, paths, ingredient=(), fluid=(), *, check_item=None):
    options = argparse.Namespace(
        port=port, mod=list(dependencies), ingredient=ingredient, fluid=fluid,
        tag_sources=dependencies.values(), check_item=check_item,
        item_alias=[], polymorph=family == "craft" and "polymorph" in dependencies,
        filtered_pack=None, retry_failed=None, partial=True,
        **{kind: kind == family for kind in FAMILIES},
    )
    return scenario(options, release, paths, CONDITIONS, body_only=True)


def generate(args, release, directory, dependencies):
    port = directory / "crates" / ("trial-" + release.sha256[:16])
    header = opening([*dependencies, port.name])
    files = scaffold(port)
    selected = set(release.data) if not args.select else set()
    for pattern in args.select:
        found = fnmatch.filter(release.data, pattern)
        if not found:
            raise ValueError(f"no release data matched {pattern!r}")
        selected.update(found)
    decisions = resolve_conditions(release, selected, args.loaded_mods, args.basin_bucket)
    active = sorted(name for name in selected if name not in decisions or decisions[name]["active"])
    groups, skipped, resources = defaultdict(list), [], {}
    by_type = {kind: family for family, kinds in FAMILIES.items() for kind in kinds}
    for row, _ in plan(release, None, None, active, set(by_type)):
        name = row["path"]
        value, raw = release.data[name]
        if row["status"] != "add":
            skipped.append({"path": name, "reason": row["status"]})
        elif name.split("/")[1] == "tags":
            resources[name] = raw
        elif name.split("/")[1] == "recipe" and value["type"] in by_type:
            groups[by_type[value["type"]]].append(name)
        else:
            skipped.append({"path": name, "reason": "no recipe check"})
    if groups.keys() & {"basin", "bottling", "grind", "fan", "depot", "mechanical"} and "create" not in dependencies:
        raise ValueError("Create recipes require --dependency <path>/create.mmc")
    # Write tags first so generated checks can choose examples from the new release.
    data = port / "resources/data"
    files.update({data / key: raw for key, raw in resources.items()})
    write_files(files)
    script, cases = ["\n".join(header) + "\n"], {}
    for family in FAMILIES:
        if family not in groups:
            continue
        steps, checked, omitted, _ = family_cases(port, dependencies, release, family, groups[family],
                                                  args.ingredient, args.fluid)
        skipped.extend(omitted)
        if checked:
            cases[family] = checked
            script.append(steps)
    tested = [case["path"] for batch in cases.values() for case in batch]
    duplicates = identical_recipes(release, tested, dependencies)
    evidence = {
        "sha256": release.sha256, "dependencies": {name: dep.sha256 for name, dep in dependencies.items()},
        "cases": cases, "skipped": skipped, "tags": sorted(resources), "identical_in_dependencies": duplicates,
        "unselected": sorted(set(release.data) - selected),
        "loaded_mods": sorted(args.loaded_mods) if args.loaded_mods else None, "conditions": decisions,
        "review": [e for e in release.changes(None) if e["kind"] in {"class", "mixin", "nested"}],
    }
    report = directory / "recipes.json"
    report.write_text(json.dumps(evidence, sort_keys=True, indent=2), encoding="utf-8")
    if not tested:
        raise ValueError(f"no recipes can be exercised, see {report}")
    if skipped and not args.partial:
        raise ValueError(f"{len(skipped)} unsupported entries, see {report} or use --partial")
    script.append("bot quit\nstop\n")
    recipe = directory / "recipes.txt"
    write_files({recipe: "".join(script).encode(),
                 **{data / name: release.data[name][1] for name in tested}})
    resources.update({name: release.data[name][1] for name in tested})
    return port.name, recipe, resources, evidence


def run(args):
    start = time.monotonic()
    release = Release(args.jar, basin_bucket=args.basin_bucket)
    directory = new_workspace("recipes-")
    dependencies = stage_dependencies(args.dependency, directory, "trial-" + release.sha256[:16])
    package, recipe, resources, report = generate(args, release, directory, dependencies)
    generated = time.monotonic()
    result = {
        "status": "generated", "output": str(directory), "sha256": release.sha256,
        "recipes": {name: len(batch) for name, batch in report["cases"].items()},
        "identical_in_dependencies": len(report["identical_in_dependencies"]),
        "inactive": sum(not row["active"] for row in report["conditions"].values()),
        "tags": len(report["tags"]), "skipped": len(report["skipped"]), "unselected": len(report["unselected"]),
        "review": dict(Counter(e["kind"] for e in report["review"])),
        "seconds": {"extract": round(generated - start, 2)},
    }
    if args.trial:
        built = build_and_run(directory, [package], recipe, args, [args.jar, *args.asset_jar], dependencies,
                              lambda path: compare_package(path, resources))
        end = time.monotonic()
        result["status"] = "pass"
        result["seconds"].update(build=round(built - generated, 2), verify=round(end - built, 2),
                                 total=round(end - start, 2))
    (directory / "summary.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    print(json.dumps(result, indent=2))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--dependency", type=Path, action="append", default=[], help="trusted local .mmc package")
    parser.add_argument("--asset-jar", type=Path, action="append", default=[], help="local asset source for a dependency")
    parser.add_argument("--select", action="append", default=[], help="data path glob, default all")
    parser.add_argument("--ingredient", action="append", default=[], help="tag example in namespace:tag=namespace:item form")
    parser.add_argument("--fluid", action="append", default=[], help="fluid tag example for basins")
    parser.add_argument("--basin-bucket", type=int, choices=(1000, 81000))
    parser.add_argument("--loaded-mods", type=mod_list, help="complete comma-separated Java mod IDs for this trial")
    parser.add_argument("--partial", action="store_true", help="skip unsupported entries and list them in recipes.json")
    parser.add_argument("--trial", action="store_true", help="build and run the generated checks")
    parser.add_argument("--bin-dir", type=Path, help="directory containing pack-dev and moddedmc-bot")
    parser.add_argument("--port-number", type=int, default=25565)
    args = parser.parse_args(argv)
    if not args.trial and (args.bin_dir or args.asset_jar):
        parser.error("--bin-dir and --asset-jar require --trial")
    try:
        run(args)
    except (OSError, ValueError, RuntimeError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
