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
                      target_recipe, write_files)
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


def machine_recipe_policy(release, rules):
    """Only declared recipe families get the native reload adapter."""
    if (not isinstance(rules, dict) or set(rules) - {"codec", "ingredient", "result", "rust_module", "book", "loader", "return_generation", "types", "file_policy", "fluid_recipes"}
            or not {"rust_module", "book", "loader", "return_generation", "types"} <= rules.keys()
            or "ingredient" in rules and rules["ingredient"] not in ("item_tag_union", "legacy_create_union")
            or "result" in rules and rules["result"] not in ("legacy_wrapped", "fields_f64", "fields_f32")
            or rules["loader"] not in ("items", "native")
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
    if "file_policy" in rules and (not codec or rules["file_policy"] != (
            "exclude_manual_only" if codec[0] == "create_processing" else "all")):
        raise ValueError("resource policy does not match the reviewed machine codec")
    found = {value.get("type") for name, (value, _) in release.data.items()
             if name.split("/")[1] == "recipe" and isinstance(value, dict)
             and isinstance(value.get("type"), str) and name not in release.issues}
    if codec:
        # These codecs consume the actual merged resource again at every generation. Do not
        # emit a working-looking next-release adapter for a rule its native reader cannot model.
        # Per-world tag contents are purposely not evaluated by the offline importer.
        for name, (value, _) in release.data.items():
            if (name.split("/")[1] == "recipe" and isinstance(value, dict)
                    and value.get("type") in kinds and condition_fields(value)):
                try:
                    bind(predicate(value, live_tags=True), {})
                except ValueError as error:
                    raise ValueError(f"{name}: unsupported machine recipe condition: {error}") from error
    if missing := set(kinds) - found:
        raise ValueError(f"machine recipe family missing in pinned release: {min(missing)}")
    return rules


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
    for name, (value, source) in sorted(release.data.items()):
        if not name.startswith(namespace + "/recipe/") or not isinstance(value, dict):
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


def machine_recipe_module(rules):
    module, book = rules["rust_module"], rules["book"]
    ready = f"(u64, Arc<{book}>)" if rules["return_generation"] else f"Arc<{book}>"
    if rules["loader"] == "items" and rules.get("file_policy") == "all":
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
    return f"""// Generated by scripts/port_recipes.py from the reviewed machine recipe family.
use std::sync::Arc;

use moddedmc_api::resources::{{RecipeCache, Resources}};

use crate::{module}::{book};

static CACHE: RecipeCache<{book}> = RecipeCache::new();

pub(crate) fn current(resources: Resources) -> Option<{ready}> {{
    {body}
}}
{machine_codec_module(rules)}""".encode()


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
