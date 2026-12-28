#!/usr/bin/env python3
"""Trace Jigsaw sets into release templates, including connections inside NBT."""

import argparse
import fnmatch
import hashlib
import json
import os
import re
import struct
import sys
import tempfile
import zipfile
import zlib
from collections import defaultdict
from itertools import chain
from pathlib import Path

from port_classfile import read_classes, reuse_registration_process
from port_registry import ASSETS
from port_crafting import item
from port_jar import CONDITIONS, Release, canonical, decode, local_data, safe_path, tag_member

MAX_TEMPLATE = 8 << 20  # pack-mod.ps1 and the host's per-resource limit
MAX_BATCH = 32 << 20
MAX_ALIAS_CONTEXT_NODES = 65536  # bound only new context-dependent pool/template visits
MAX_ALIAS_CONTEXTS = 1024
MAX_ALIAS_EXPANSIONS = 65536
MAX_ALIAS_DEPTH = 32
MAX_NATIVE_I32 = (1 << 31) - 1
# Bound recursive native RawProcessor conversion, cap collection and execution.
# A small chain leaves headroom for the existing nested IntProvider budget and
# serde_json's normal input nesting limit; this is an importer review bound.
MAX_CAPPED_CHAIN = 16
# Native raw Jigsaw list elements recurse through an object and a child array.
# Leave headroom under serde_json's normal nesting limit; this conservative
# importer review bound is not an exact codec or whole-document depth check.
MAX_JIGSAW_LIST_DEPTH = 32
# Native get_shuffled_elements expands each weight into repeated Arc entries
# before shuffling. Bound each raw pool's expanded count for review; this is
# not a codec limit or a bound on combined target/fallback and recursive work.
MAX_JIGSAW_EXPANDED_WEIGHT = 65536
# Structure-set selection draws a signed i32 bound in the engine's weighted
# order. Jigsaw pool elements have a separate narrower per-entry limit.
MAX_SET_WEIGHT = MAX_NATIVE_I32
# Native exclusion checks use unchecked signed chunk +/- radius arithmetic
# and visit an inclusive square per referenced set. Keep a conservative
# importer review limit (not a claim about the current upstream codec).
# Radius zero retains the previously admitted same-chunk native behavior.
MAX_STRUCTURE_EXCLUSION_RADIUS = 16
# The raw native loop visits every authored other_set selector independently,
# even if the importer's dependency graph folds repeated canonical targets.
# Bound one zone's selector count (not an upstream codec or total recursion
# work guarantee) and require review for duplicate canonical selectors.
MAX_STRUCTURE_EXCLUSION_SELECTORS = 16
# The native gravity processor adds column height + offset + template block y
# before its final height check. Use the existing conservative Jigsaw vertical
# review reach for raw offsets, not a native codec limit or full geometry proof.
MAX_STRUCTURE_GRAVITY_OFFSET = 4064
# Runtime worldgen_overrides::read_json rejects structure and structure-set
# source JSON above 8 MiB on both file and packaged-byte paths.
MAX_NATIVE_STRUCTURE_JSON = 8 * 1024 * 1024
VANILLA = ASSETS / "datapack/data"
PROCESSORS = {"rule", "block_rot", "block_age", "block_ignore", "gravity", "protected_blocks", "blackstone_replace",
              "jigsaw_replacement", "lava_submerged_block", "capped", "nop"}
SET = "worldgen/structure_set"
STRUCTURE = "worldgen/structure"
POOL = "worldgen/template_pool"
PROCESSOR = "worldgen/processor_list"
BIOME_TAG = "tags/worldgen/biome"
BIOME = "worldgen/biome"
FEATURE = "worldgen/placed_feature"
LOOT = "loot_table"
PREDICATE = "predicate"
MAX_LOOT_CONDITION_DEPTH = 128  # native Parser::condition recursion guard
TEMPLATE = "structure"
# Engine-only receipt: the generated EntityType::from_name table is built
# from assets/entities.json, not a dynamically staged datapack definition.
NATIVE_ENTITY_REGISTRY = "minecraft/engine_registry/entities.json"
# Receipt key only: this static registry is generated Rust, not staged JSON.
NATIVE_TRIAL_REGISTRY = "minecraft/engine_registry/trial_spawner_configs.json"
NATIVE_TRIAL_DEFAULT_LOOT = "minecraft/engine_registry/trial_spawner_ominous_default.json"


def key(value):
    if not isinstance(value, str) or not value or len(value) > 256:
        raise ValueError("invalid structure reference")
    return item(value if ":" in value else "minecraft:" + value)


def resource(kind, name):
    ns, path = key(name).split(":")
    return canonical(f"{ns}/{kind}/{path}" + (".nbt" if kind == TEMPLATE else ".json"))


def structure_json_size(path, raw):
    # Other definition kinds use different native readers; preserve their
    # existing admission policy here.
    if (path.partition("/")[2].startswith((SET + "/", STRUCTURE + "/"))
            and len(raw) > MAX_NATIVE_STRUCTURE_JSON):
        raise ValueError("structure JSON exceeds native 8 MiB size limit")


def native_entity_registry():
    asset = safe_path(ASSETS / "entities.json")
    if not asset.is_file() or not 0 < asset.stat().st_size <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine entity registry")
    with asset.open("rb") as source:
        raw = source.read(MAX_TEMPLATE + 1)
    if not 0 < len(raw) <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine entity registry")
    value, _ = decode(raw, asset)
    if (not isinstance(value, dict) or not value
            or any(not isinstance(entry, dict) for entry in value.values())):
        raise ValueError("invalid pinned engine entity registry")
    return set(value), hashlib.sha256(raw).hexdigest()


def native_template_registry():
    """Read the exact generated lookup, not a guessed raw datapack path."""
    asset = safe_path(ASSETS.parent / "crates/pumpkin-data/src/generated/structure_template.rs")
    if not asset.is_file() or not 0 < asset.stat().st_size <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine static template registry")
    with asset.open("rb") as source:
        raw = source.read(MAX_TEMPLATE + 1)
    if not 0 < len(raw) <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine static template registry")
    source = raw.decode("utf-8")
    names = re.search(r"^static TEMPLATE_NAMES: \[&str; ([0-9]+)usize\] = \[\r?\n(.*?)^\];\s*$",
                      source, re.M | re.S)
    templates = re.search(r"^static TEMPLATES: \[StaticStructureTemplate; ([0-9]+)usize\] = \[\r?\n(.*?)^\];\s*$",
                          source, re.M | re.S)
    # The cache canonicalizes its input; the namespaced branch's exact
    # ordered names-to-template lookup is the relevant native admission.
    lookup = re.search(r"^pub fn get_structure_template\(path: &str\)"
                       r" -> Option<&'static StaticStructureTemplate> \{\s*"
                       r"if path\.contains\(':'\) \{\s*TEMPLATE_NAMES\s*"
                       r"\.binary_search\(&path\)\s*\.ok\(\)\s*\.map\(\|i\| &TEMPLATES\[i\]\)\s*\}",
                       source, re.M)
    # Current generated tables embed compressed blocks and NBT in this
    # file. Do not promote a future externally stored representation on
    # the strength of the source text's name hash alone.
    if (names is None or templates is None or lookup is None
            or len(re.findall(r"^static TEMPLATE_NAMES:", source, re.M)) != 1
            or len(re.findall(r"^static TEMPLATES:", source, re.M)) != 1
            or source.count("pub fn get_structure_template(") != 1
            or re.search(r"\binclude(?:_bytes|_str)?!\s*\(", source)
            or any(re.search(r'^static ' + data + r'\s*:\s*&\s*\[u8\]\s*=\s*b"', source, re.M) is None
                   for data in ("PACKED_BLOCKS", "NBT_BLOB_DATA"))):
        raise ValueError("invalid pinned engine static template registry")
    # Consume the whole fixed generated table, not just its declared
    # length, before pairing each name with its same-index record.
    template_record = re.compile(
        r"\s*StaticStructureTemplate \{\s*size: \[-?[0-9]+i32, -?[0-9]+i32, -?[0-9]+i32\],"
        + "".join(r"\s*" + field + r": [0-9]+" + suffix + "," for field, suffix in (
            ("block_count", "u32"), ("blocks_start", "u32"), ("blocks_len", "u32"),
            ("palettes_start", "u32"), ("block_entities_start", "u32"), ("entities_start", "u32"),
            ("author_idx", "u16"), ("palettes_len", "u16"), ("block_entities_len", "u16"),
            ("entities_len", "u16")))
        + r"\s*\},")
    offset, count = 0, 0
    body = templates[2]
    while offset < len(body):
        record = template_record.match(body, offset)
        if record is None:
            if body[offset:].strip():
                raise ValueError("invalid pinned engine static template registry")
            break
        count += 1
        offset = record.end()
    if count != int(templates[1]):
        raise ValueError("invalid pinned engine static template registry")
    rows = []
    for row in names[2].splitlines():
        entry = re.fullmatch(r'\s*"([a-z0-9_.-]+:[a-z0-9_./-]+)",\s*', row)
        if entry is None or key(entry[1]) != entry[1]:
            raise ValueError("invalid pinned engine static template registry")
        rows.append(entry[1])
    if (not rows or len(rows) != int(names[1]) or len(rows) != int(templates[1])
            or rows != sorted(set(rows))):
        raise ValueError("invalid pinned engine static template registry")
    return set(rows), hashlib.sha256(raw).hexdigest()


def engine_template_digest(path, registry):
    if not path.startswith("minecraft/structure/") or not path.endswith(".nbt"):
        raise ValueError(f"unavailable engine resource {path}")
    name = "minecraft:" + path[len("minecraft/structure/"):-len(".nbt")]
    names, digest = registry
    if name not in names:
        raise ValueError(f"unavailable engine resource {path}")
    # Opaque static leaf: the source digest binds the packed blocks,
    # palette, and embedded NBT data as well as the actual name table.
    return digest


def native_biome_registry():
    """Actual static membership for the engine's literal Biome::from_name fallback."""
    asset = safe_path(ASSETS.parent / "crates/pumpkin-data/src/generated/biome.rs")
    if not asset.is_file() or not 0 < asset.stat().st_size <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine static biome registry")
    with asset.open("rb") as source:
        raw = source.read(MAX_TEMPLATE + 1)
    if not 0 < len(raw) <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine static biome registry")
    source = raw.decode("utf-8")
    loader = safe_path(ASSETS.parent / "crates/pumpkin-world/src/generation/worldgen_overrides.rs")
    if not loader.is_file() or not 0 < loader.stat().st_size <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine static biome fallback")
    with loader.open("rb") as handle:
        loader_raw = handle.read(MAX_TEMPLATE + 1)
    if not 0 < len(loader_raw) <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine static biome fallback")
    # Actual structure admission resolves staged tag members first,
    # falling back to generated numeric tag IDs, or literal Biome lookup.
    native_holder = """use pumpkin_data::structures::{Structure, StructureKeys};
        use pumpkin_worldgen_model::structure::{StructureSetStruct, StructureStruct};
        let mut registry = pumpkin_data::structure_registry::StructureRegistry::vanilla();
        let biome_ids = |biomes: &HolderSetJson| -> Result<Vec<u16>, String> {
        let mut ids = Vec::new();
        for entry in biomes.entries() {
            if let Some(tag) = entry.strip_prefix('#') {
                let tag = pumpkin_data::structure_registry::full_id(tag);
                match self.biome_tags.get(&tag) {
                    Some(members) => ids.extend_from_slice(members),
                    None => ids.extend_from_slice(
                        pumpkin_data::tag::get_tag_ids(
                            pumpkin_data::tag::RegistryKey::WorldgenBiome, &tag,
                        )
                        .ok_or_else(|| format!("unknown biome tag {tag}"))?,
                    ),
                }
            } else {
                let biome = Biome::from_name(entry).ok_or_else(|| format!("unknown biome {entry}"))?;
                ids.push(u16::from(biome.id));
            }
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
        };"""
    loader_source = loader_raw.decode("utf-8")
    install = re.search(r"^    pub fn install_structures\(&self\) -> Result<\(\), String> \{(.*?)^    \}\s*$",
                        loader_source, re.M | re.S)
    # Verify the closure at the start of the actual function and its
    # live structure-registration use, not just a stale snippet elsewhere.
    # Unrecognized future admission paths require review.
    used = (r'^\s*registry\.set_biomes\(\s*key,\s*biome_ids\(&structure\.biomes\)'
            r'\.map_err\(\|error\| format!\("structure \{id\}: \{error\}"\)\)\?,\s*\);')
    if (install is None or loader_source.count("pub fn install_structures(") != 1
            or not re.sub(r"\s+", "", install[1]).startswith(re.sub(r"\s+", "", native_holder))
            or len(re.findall(used, install[1], re.M)) != 1):
        raise ValueError("invalid pinned engine static biome fallback")
    names = re.search(r"^\s*pub const ALL: &'static \[&'static Self\] = &\[(.*?)^\s*\];\s*$",
                      source, re.M | re.S)
    if (names is None or "let name = name.strip_prefix(\"minecraft:\").unwrap_or(name);" not in source
            or re.search(r"Self::ALL\s*\.binary_search_by_key\(&name, \|biome\| biome\.registry_id\)"
                         r"\s*\.ok\(\)\s*\.map\(\|idx\| Self::ALL\[idx\]\)", source) is None):
        raise ValueError("invalid pinned engine static biome registry")
    declarations = {}
    for row in re.finditer(r"^\s*pub const ([A-Z0-9_]+): Biome = Biome \{\s*id: ([0-9]+),"
                           r'\s*registry_id: "([a-z0-9_./-]+)",', source, re.M):
        const, slot, name = row.groups()
        if const in declarations or not 0 <= int(slot) < 256:
            raise ValueError("invalid pinned engine static biome registry")
        declarations[const] = ("minecraft:" + name, int(slot))
    ordered = []
    for line in names[1].splitlines():
        if not line.strip():
            continue
        row = re.fullmatch(r"\s*&Self::([A-Z0-9_]+),\s*", line)
        if row is None or row[1] not in declarations:
            raise ValueError("invalid pinned engine static biome registry")
        ordered.append(declarations[row[1]])
    if (not ordered or len(ordered) != len(declarations)
            or len({index for _, index in ordered}) != len(ordered)
            or [name for name, _ in ordered] != sorted({name for name, _ in ordered})):
        raise ValueError("invalid pinned engine static biome registry")
    provenance = hashlib.sha256(raw).digest() + hashlib.sha256(loader_raw).digest()
    return dict(ordered), hashlib.sha256(provenance).hexdigest()


def native_biome_tag_registry(biomes):
    """Validate complete WorldgenBiome tag mappings and actual numeric member IDs."""
    asset = safe_path(ASSETS.parent / "crates/pumpkin-data/src/generated/tag.rs")
    if not asset.is_file() or not 0 < asset.stat().st_size <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine static biome tag registry")
    with asset.open("rb") as source:
        raw = source.read(MAX_TEMPLATE + 1)
    if not 0 < len(raw) <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine static biome tag registry")
    source = raw.decode("utf-8")
    module = re.search(r"^pub mod WorldgenBiome \{\s*use super::\{PackedStrSlice, Tag\};(.*?)^\}\s*$",
                       source, re.M | re.S)
    table = re.search(r"^static WORLDGENBIOME_TAGS: TagMap<'static> = TagMap\(&\[(.*?)^\]\);\s*$",
                      source, re.M | re.S)
    if (module is None or table is None
            or re.search(r"RegistryKey::WorldgenBiome\s*=>\s*&WORLDGENBIOME_TAGS,", source) is None
            or re.search(r"get_latest_map\(tag_category\)\.get\(tag\)\.map\(\|t\| t\.1\)", source) is None
            or re.search(r"self\.0\s*\.binary_search_by_key\(&key, \|&\(k, _\)\| k\)"
                         r"\s*\.ok\(\)\s*\.map\(\|i\| &self\.0\[i\]\.1\)", source) is None):
        raise ValueError("invalid pinned engine static biome tag registry")
    values, biome_digest = biomes
    record = re.compile(r'\s*pub const ([A-Z0-9_]+): Tag =\s*\(\s*PackedStrSlice\(\s*'
                        r'"([a-z0-9_./:\\-]*)"\s*,?\s*\),\s*&\[([0-9u,\s]*)\],\s*'
                        r'"([a-z0-9_.-]+:[a-z0-9_./-]+)"\s*,?\s*\);')
    # Generated string/ID arrays are distinct representations. Native
    # install_structures uses IDs, so require both describe the same
    # selected members, without claiming dynamic overlay behavior.
    offset, definitions = 0, {}
    body = module[1]
    while offset < len(body):
        row = record.match(body, offset)
        if row is None:
            if body[offset:].strip():
                raise ValueError("invalid pinned engine static biome tag registry")
            break
        const, names, numeric, tag = row.groups()
        members = ["minecraft:" + name for name in names.split(r"\0")] if names else []
        id_fields = [value.strip() for value in numeric.split(",") if value.strip()]
        if (const in definitions or key(tag) != tag
                or any(member not in values for member in members)
                or re.fullmatch(r"\s*(?:[0-9]+u16(?:\s*,\s*[0-9]+u16)*\s*,?\s*)?", numeric) is None):
            raise ValueError("invalid pinned engine static biome tag registry")
        ids = [int(field[:-3]) for field in id_fields]
        if ids != sorted({values[member] for member in members}) or len(ids) != len(members):
            raise ValueError("invalid pinned engine static biome tag registry")
        definitions[const] = tag
        offset = row.end()
    lookup = re.compile(r'\s*\(\s*"([a-z0-9_.-]+:[a-z0-9_./-]+)",\s*&WorldgenBiome::'
                        r"([A-Z0-9_]+),?\s*\),")
    offset, tags = 0, []
    body = table[1]
    while offset < len(body):
        row = lookup.match(body, offset)
        if row is None:
            if body[offset:].strip():
                raise ValueError("invalid pinned engine static biome tag registry")
            break
        tag, const = row.groups()
        if definitions.get(const) != tag:
            raise ValueError("invalid pinned engine static biome tag registry")
        tags.append(tag)
        offset = row.end()
    if not tags or len(tags) != len(definitions) or tags != sorted(set(tags)):
        raise ValueError("invalid pinned engine static biome tag registry")
    # Both generated files define the ID-based leaf. Bind the exact
    # binary digest of the biome registry and the full tag source bytes.
    return set(tags), hashlib.sha256(bytes.fromhex(biome_digest) + raw).hexdigest()


def native_biome_path(path):
    namespace, remainder = path.split("/", 1)
    if not path.endswith(".json"):
        return None
    for kind, namespaces in ((BIOME, ("minecraft",)), (BIOME_TAG, ("minecraft", "c"))):
        prefix = kind + "/"
        if namespace in namespaces and remainder.startswith(prefix):
            return kind, key(namespace + ":" + remainder[len(prefix):-len(".json")])
    return None


def native_loot_registry():
    """Exact compiled loot archive membership and static named predicate keys."""
    directory = ASSETS.parent / "crates/pumpkin-data/src/generated"
    source_file = safe_path(directory / "loot_table.rs")
    bundle_file = safe_path(directory / "loot_table_bundle.bin.gz")
    loader_file = safe_path(ASSETS.parent / "crates/pumpkin-core/src/data/datapack/loot_modifier_loader.rs")

    def read(path):
        if not path.is_file() or not 0 < path.stat().st_size <= MAX_TEMPLATE:
            raise ValueError("unavailable pinned engine static loot registry")
        with path.open("rb") as handle:
            data = handle.read(MAX_TEMPLATE + 1)
        if not 0 < len(data) <= MAX_TEMPLATE:
            raise ValueError("unavailable pinned engine static loot registry")
        return data

    source_bytes, compressed, loader_bytes = read(source_file), read(bundle_file), read(loader_file)
    source = source_bytes.decode("utf-8")
    loader = loader_bytes.decode("utf-8")
    # Actual native lazy lookup uses this static fallback after its
    # dynamic table or shared named predicate map. Anchor each live
    # method path instead of accepting unrelated old snippet text.
    native_paths = (
        """fn raw(&self, key: &str) -> Option<LootTableHandle> {
            self.tables.get(key).and_then(LootTableEntry::resolve)
                .map(LootTableHandle::Dynamic)
                .or_else(|| pumpkin_data::loot_table::get_loot_table(key).map(LootTableHandle::Dynamic))
        }""",
        """let full_key = if key.contains(':') { key.to_owned() } else { format!("minecraft:{key}") };""",
        """predicates.as_ref().and_then(|map| map.get(&(p_ns.to_owned(), p_path.to_owned())))
                .and_then(|json| serde_json::from_str(json).ok())
                .or_else(|| { pumpkin_data::loot_table::get_loot_predicate(&format!("{p_ns}:{p_path}"))
                    .cloned() })""",
    )
    raw_lookup = re.search(r"^    fn raw\(&self, key: &str\) -> Option<LootTableHandle> \{(.*?)^    \}\s*$",
                           loader, re.M | re.S)
    outer_lookup = re.search(r"^    pub fn get\(&self, key: &str\) -> Option<LootTableHandle> \{(.*?)^    \}\s*$",
                             loader, re.M | re.S)
    lazy_lookup = re.search(r"^    fn resolve\(&self\) -> Option<Arc<DynamicLootTable>> \{(.*?)^    \}\s*$",
                            loader, re.M | re.S)
    if (raw_lookup is None or outer_lookup is None or lazy_lookup is None
            or loader.count("fn raw(&self, key: &str)") != 1
            or loader.count("pub fn get(&self, key: &str)") != 1
            or loader.count("fn resolve(&self)") != 1
            or re.sub(r"\s+", "", raw_lookup[0]) != re.sub(r"\s+", "", native_paths[0])
            or not re.sub(r"\s+", "", outer_lookup[1]).startswith(re.sub(r"\s+", "", native_paths[1]))
            or re.sub(r"\s+", "", native_paths[2]) not in re.sub(r"\s+", "", lazy_lookup[1])
            or re.search(r"let table = pumpkin_util::loot_table::parser::parse_loot_table_with_predicates"
                         r"\(\s*&content,\s*&\|name\| \{", lazy_lookup[1]) is None
            or re.search(r"let base = self\s*\.raw\(&full_key\)\s*\.or_else\(\|\| self\.raw\(key\)\)\?",
                         outer_lookup[1]) is None):
        raise ValueError("invalid pinned engine static loot fallback path")
    expected_layout = """let count = u32::from_le_bytes(data[0..4].try_into().unwrap()) as usize;
        let mut entries = Vec::with_capacity(count);
        let mut cursor = 4usize;
        for _ in 0..count {
            let key_len = u16::from_le_bytes(data[cursor..cursor + 2].try_into().unwrap()) as usize;
            let json_len = u32::from_le_bytes(data[cursor + 2..cursor + 6].try_into().unwrap()) as usize;
            cursor += 6;
            let key_start = cursor as u32;
            let key_end = (cursor + key_len) as u32;
            cursor += key_len;
            let json_start = cursor as u32;
            let json_end = (cursor + json_len) as u32;
            cursor += json_len;
            entries.push((key_start, key_end, json_start, json_end));
        }"""
    archive_load = re.search(r"^    fn load\(\) -> Self \{(.*?)^    \}\s*$", source, re.M | re.S)
    get_table = re.search(r"^pub fn get_loot_table\(key: &str\) -> Option<Arc<DynamicLootTable>> \{"
                          r"(.*?)^\}\s*$", source, re.M | re.S)
    lookup_prefix = """let key = key.strip_prefix("minecraft:").unwrap_or(key);
        let archive = ARCHIVE.get_or_init(LootTableArchive::load);
        let index = archive.entries"""
    if (archive_load is None or get_table is None
            or source.count("fn load() -> Self") != 1
            or source.count("pub fn get_loot_table(") != 1
            or not re.sub(r"\s+", "", archive_load[1]).startswith(re.sub(r"\s+", "", """
                let mut decoder = flate2::read::GzDecoder::new(LOOT_TABLE_BUNDLE_GZ);
                let mut data = Vec::new();
                decoder.read_to_end(&mut data).expect("bundled vanilla loot table archive is valid gzip");
                """ + expected_layout))
            or re.sub(r"\s+", "", """
                Self { data: data.into_boxed_slice(), entries: entries.into_boxed_slice(), }
                """) not in re.sub(r"\s+", "", archive_load[1])
            or re.search(r'^static LOOT_TABLE_BUNDLE_GZ: &\[u8\] = include_bytes!\("loot_table_bundle\.bin\.gz"\);\s*$',
                         source, re.M) is None
            or not re.sub(r"\s+", "", get_table[1]).startswith(re.sub(r"\s+", "", lookup_prefix))
            or re.search(r"\.binary_search_by\(\|\&\(start, end, _, _\)\|\s*\{\s*"
                         r"let entry_key = std::str::from_utf8\(&archive\.data\[start as usize\.\.end as usize\]\)"
                         r"\s*\.expect\(\"bundled loot table key is valid UTF-8\"\);\s*"
                         r"entry_key\.cmp\(key\)\s*\}\)\s*\.ok\(\)\?", get_table[1]) is None
            or not re.sub(r"\s+", "", get_table[1]).endswith(re.sub(r"\s+", "", """
                let parsed = Arc::new(
                    pumpkin_util::loot_table::parser::parse_loot_table_with_predicates(
                        archive.json_at(index), &|name| get_loot_predicate(name).cloned(),
                    ).expect("bundled vanilla loot table parses cleanly"),
                );
                let mut guard = cache.write().unwrap_or_else(std::sync::PoisonError::into_inner);
                Some(Arc::clone(guard.entry(index).or_insert(parsed)))
                """))):
        raise ValueError("invalid pinned engine static loot registry")
    # Rust's GzDecoder reads one member. Reject concatenated streams,
    # trailing bytes, incomplete CRC or decompression above the bound,
    # rather than admitting names from bytes native will not read.
    try:
        decoder = zlib.decompressobj(16 + zlib.MAX_WBITS)
        data = decoder.decompress(compressed, MAX_BATCH + 1)
    except zlib.error as error:
        raise ValueError("invalid pinned engine static loot archive") from error
    if (not decoder.eof or decoder.unused_data or decoder.unconsumed_tail
            or not 4 <= len(data) <= MAX_BATCH):
        raise ValueError("invalid pinned engine static loot archive")
    count, = struct.unpack_from("<I", data)
    if not 0 < count <= 65536:
        raise ValueError("invalid pinned engine static loot archive")
    offset, names = 4, []
    for _ in range(count):
        if offset + 6 > len(data):
            raise ValueError("invalid pinned engine static loot archive")
        name_size, json_size = struct.unpack_from("<HI", data, offset)
        offset += 6
        end_name, end_json = offset + name_size, offset + name_size + json_size
        if not 0 < name_size <= 246 or not 0 < json_size <= MAX_TEMPLATE or end_json > len(data):
            raise ValueError("invalid pinned engine static loot archive")
        bare = data[offset:end_name].decode("utf-8")
        name = "minecraft:" + bare
        if ":" in bare or key(name) != name:
            raise ValueError("invalid pinned engine static loot archive")
        # Bound and decode the actual complete payload, not inferred names.
        payload = data[end_name:end_json]
        if payload.startswith(b"\xef\xbb\xbf"):
            raise ValueError("invalid pinned engine static loot archive")
        value, _ = decode(payload, name)
        if not isinstance(value, dict):
            raise ValueError("invalid pinned engine static loot archive")
        names.append(name)
        offset = end_json
    if offset != len(data) or names != sorted(set(names)):
        raise ValueError("invalid pinned engine static loot archive")

    predicates = re.search(r"^pub fn get_loot_predicate\(key: &str\) -> Option<&'static LootPredicateValue> \{"
                           r"\s*match key \{(.*?)\s*_\s*=>\s*None\s*\}\s*\}\s*$", source, re.M | re.S)
    if predicates is None:
        raise ValueError("invalid pinned engine static loot predicate registry")
    entry = re.compile(r'\s*"([a-z0-9_.-]+:[a-z0-9_./-]+)"\s*=>\s*Some\s*\(\s*StaticLootPredicate'
                       r'\s*\(\s*"((?:\\.|[^"\\])*)"\s*\)\s*\.\s*get\s*\(\s*\)\s*\)\s*,')
    offset, keys = 0, set()
    body = predicates[1]
    while offset < len(body):
        row = entry.match(body, offset)
        if row is None:
            if body[offset:].strip():
                raise ValueError("invalid pinned engine static loot predicate registry")
            break
        name, raw_json = row.groups()
        if key(name) != name or name in keys:
            raise ValueError("invalid pinned engine static loot predicate registry")
        # Current generated Rust strings use ordinary JSON-compatible
        # escaping. A new Rust-only expression requires review.
        predicate_json = json.loads('"' + raw_json + '"')
        value, _ = decode(predicate_json.encode("utf-8"), name)
        if not isinstance(value, dict):
            raise ValueError("invalid pinned engine static loot predicate registry")
        keys.add(name)
        offset = row.end()
    if not keys:
        raise ValueError("invalid pinned engine static loot predicate registry")
    source_digest = hashlib.sha256(source_bytes)
    # The archive is included externally by its generated lookup. Bind
    # both exact source files and compressed bytes on loot leaves; named
    # predicates need both source files but not the unrelated table bytes.
    provenance = source_digest.digest() + hashlib.sha256(loader_bytes).digest()
    return (set(names), keys, hashlib.sha256(provenance + compressed).hexdigest(),
            hashlib.sha256(provenance).hexdigest())




def native_loot_path(path):
    if path.startswith("minecraft/") and path.endswith(".json"):
        for kind in (LOOT, PREDICATE):
            prefix = f"minecraft/{kind}/"
            if path.startswith(prefix):
                name = key("minecraft:" + path[len(prefix):-len(".json")])
                if resource(kind, name) == path:
                    return kind, name
    return None


def engine_loot_digest(path, registry):
    candidate = native_loot_path(path)
    if candidate is None:
        raise ValueError(f"unsupported engine loot path {path}")
    kind, name = candidate
    names, predicates, loot_digest, predicate_digest = registry
    if kind == LOOT and name in names:
        return loot_digest
    if kind == PREDICATE and name in predicates:
        return predicate_digest
    raise ValueError(f"unavailable engine resource {path}")


def native_processor_registry():
    """Read the generated processor names from the actual native fallback."""
    generated = safe_path(ASSETS.parent / "crates/pumpkin-data/src/generated/processor_list.rs")
    loader = safe_path(ASSETS.parent / "crates/pumpkin-world/src/generation/structure/template/processor.rs")

    def read(path):
        if not path.is_file() or not 0 < path.stat().st_size <= MAX_TEMPLATE:
            raise ValueError("unavailable pinned engine processor registry")
        with path.open("rb") as handle:
            raw = handle.read(MAX_TEMPLATE + 1)
        if not 0 < len(raw) <= MAX_TEMPLATE:
            raise ValueError("unavailable pinned engine processor registry")
        return raw

    raw, loader_raw = read(generated), read(loader)
    source, native = raw.decode("utf-8"), loader_raw.decode("utf-8")
    expected = '''
        let name_key = name.strip_prefix("minecraft:").unwrap_or(name);
        if let Some(processors) = DYNAMIC_PROCESSORS.get(name_key) {
            return Arc::clone(&processors);
        }
        if let Some(processors) = PROCESSOR_LIST_CACHE.get(name_key) {
            return Arc::clone(&processors);
        }
        if let Some(static_list) = StaticProcessorList::get(name_key) {
            let processors: Arc<[StructureProcessor]> = static_list
                .iter().map(StructureProcessor::from_static).collect();
            PROCESSOR_LIST_CACHE.insert(name_key.to_string(), Arc::clone(&processors));
            return processors;
        }
        tracing::warn!("Unknown structure processor list: {name}");
        Arc::from([])
    '''
    lookup = re.search(r"^pub fn load_processor_list\(name: &str\) -> Arc<\[StructureProcessor\]> \{"
                       r"(.*?)^\}\s*$", native, re.M | re.S)
    if (lookup is None or native.count("pub fn load_processor_list(") != 1
            or re.sub(r"\s+", "", lookup[1]) != re.sub(r"\s+", "", expected)):
        raise ValueError("invalid pinned engine processor fallback")

    # Generated source has the data and complete public lookup/list tables
    # in one implementation. Require each exposed name to map to its own
    # declared constant; never infer a name merely from a constant.
    method = re.search(r"^    pub fn get\(id: &str\) -> Option<&'static \[StaticProcessor\]> \{"
                       r'\s*let trimmed = id.strip_prefix\("minecraft:"\).unwrap_or\(id\);'
                       r"\s*match trimmed \{(.*?)\s*_\s*=>\s*None,\s*\}\s*\}\s*$",
                       source, re.M | re.S)
    names = re.search(r"^    pub const fn all_names\(\) -> &'static \[&'static str\] \{"
                      r"\s*&\[(.*?)\]\s*\}\s*$", source, re.M | re.S)
    declarations = re.findall(r"^    pub const ([A-Z0-9_]+): &'static \[StaticProcessor\]\s*=\s*&\[",
                              source, re.M)
    if (method is None or names is None or not declarations
            or len(set(declarations)) != len(declarations)
            or source.count("pub fn get(id: &str)") != 1
            or source.count("pub const fn all_names()") != 1
            or re.search(r"\binclude(?:_bytes|_str)?!\s*\(", source)):
        raise ValueError("invalid pinned engine processor registry")
    arm = re.compile(
        r'\s*"([a-z0-9_]+)"\s*\|\s*"(minecraft:[a-z0-9_]+)"\s*=>\s*'
        r'(?:\{\s*Some\(Self::([A-Z0-9_]+)\)\s*\}\s*,?|Some\(Self::([A-Z0-9_]+)\)\s*,)')
    body, offset, known = method[1], 0, {}
    while offset < len(body):
        row = arm.match(body, offset)
        if row is None:
            if body[offset:].strip():
                raise ValueError("invalid pinned engine processor registry")
            break
        bare, qualified, grouped, simple = row.groups()
        constant = grouped or simple
        if (qualified != "minecraft:" + bare or key(qualified) != qualified
                or qualified in known or constant != bare.upper() or constant not in declarations):
            raise ValueError("invalid pinned engine processor registry")
        known[qualified] = constant
        offset = row.end()
    listed = re.findall(r'"(minecraft:[a-z0-9_]+)"\s*,', names[1])
    if (re.sub(r'"minecraft:[a-z0-9_]+"\s*,', "", names[1]).strip()
            or listed != sorted(set(listed)) or set(listed) != set(known)
            or set(known.values()) != set(declarations)):
        raise ValueError("invalid pinned engine processor registry")
    digest = hashlib.sha256(hashlib.sha256(raw).digest() + hashlib.sha256(loader_raw).digest()).hexdigest()
    return set(known), digest


def native_processor_path(path):
    prefix = "minecraft/worldgen/processor_list/"
    if path.startswith(prefix) and path.endswith(".json"):
        name = key("minecraft:" + path[len(prefix):-len(".json")])
        if resource(PROCESSOR, name) == path:
            return name
    return None


def engine_processor_digest(path, registry):
    name = native_processor_path(path)
    names, digest = registry
    if name is None or name not in names:
        raise ValueError(f"unavailable engine resource {path}")
    return digest


def native_pool_registry():
    """Decode the actual generated pool index as bounded opaque memberships."""
    directory = ASSETS.parent / "crates/pumpkin-data/src/generated"
    loader = safe_path(ASSETS.parent / "crates/pumpkin-world/src/generation/structure/structures/jigsaw.rs")

    def read(path):
        path = safe_path(path)
        if not path.is_file() or not 0 < path.stat().st_size <= MAX_TEMPLATE:
            raise ValueError("unavailable pinned engine template pool registry")
        with path.open("rb") as handle:
            raw = handle.read(MAX_TEMPLATE + 1)
        if not 0 < len(raw) <= MAX_TEMPLATE:
            raise ValueError("unavailable pinned engine template pool registry")
        return raw

    source_raw = read(directory / "template_pool.rs")
    compressed = read(directory / "template_pools.bin.gz")
    loader_raw = read(loader)
    source, native = source_raw.decode("utf-8"), loader_raw.decode("utf-8")

    def compact(text):
        return re.sub(r"\s+", "", re.sub(r"(?m)^[ \t]*//[^\r\n]*\r?$", "", text))

    discovery = re.search(r"^    pub fn discover\(id: &str\) -> Option<Arc<Self>> \{(.*?)^    \}\s*$",
                          native, re.M | re.S)
    expected_discovery = '''
        let canonical_id = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
        if let Some(pool) = DYNAMIC_POOLS.get(&canonical_id) { return Some(Arc::clone(&pool)); }
        if let Some(pool) = TEMPLATE_POOL_CACHE.get(&canonical_id) { return Some(Arc::clone(&pool)); }
        if canonical_id == "minecraft:empty" || id == "empty" {
            let pool = Arc::new(Self {
                id: "minecraft:empty".to_string(),
                fallback: "minecraft:empty".to_string(),
                elements: Vec::new(), preferred: Vec::new(), max_size: OnceLock::new(),
            });
            TEMPLATE_POOL_CACHE.insert(canonical_id, Arc::clone(&pool));
            return Some(pool);
        }
        if let Some(static_pool) = pumpkin_data::template_pool::get_template_pool(&canonical_id) {
            let pool = Self::with_additions(Arc::new(Self::from_static(static_pool)));
            TEMPLATE_POOL_CACHE.insert(canonical_id, Arc::clone(&pool));
            return Some(pool);
        }
        None
    '''
    if (discovery is None or native.count("pub fn discover(id: &str)") != 1
            or compact(discovery[1]) != compact(expected_discovery)):
        raise ValueError("invalid pinned engine template pool fallback")
    expected_methods = (
        ("new", "const fn new(buf: &'a [u8]) -> Self", '''
            Self { buf, pos: 0 }
        '''),
        ("read_u8", "fn read_u8(&mut self) -> u8", '''
            let v = self.buf[self.pos]; self.pos += 1; v
        '''),
        ("read_u16", "fn read_u16(&mut self) -> u16", '''
            let v = u16::from_le_bytes([self.buf[self.pos], self.buf[self.pos + 1]]);
            self.pos += 2; v
        '''),
        ("read_u32", "fn read_u32(&mut self) -> u32", '''
            let v = u32::from_le_bytes([
                self.buf[self.pos], self.buf[self.pos + 1], self.buf[self.pos + 2], self.buf[self.pos + 3],
            ]);
            self.pos += 4; v
        '''),
        ("read_bytes", "fn read_bytes(&mut self, len: usize) -> &'a [u8]", '''
            let out = &self.buf[self.pos..self.pos + len]; self.pos += len; out
        '''),
        ("read_str", "fn read_str(&mut self, strings: &[&'static str]) -> &'static str", '''
            strings[usize::from(self.read_u16())]
        '''),
        ("read_kind", "fn read_kind(&mut self, strings: &[&'static str]) -> StaticPoolElementKind", '''
            match self.read_u8() {
                0 => StaticPoolElementKind::Empty,
                1 => {
                    let location = self.read_str(strings);
                    let processors = self.read_str(strings);
                    let legacy = self.read_u8() != 0;
                    StaticPoolElementKind::Single { location, processors, legacy, }
                }
                2 => {
                    let len = usize::from(self.read_u16());
                    let mut children = Vec::with_capacity(len);
                    for _ in 0..len { children.push(self.read_kind(strings)); }
                    StaticPoolElementKind::List(Box::leak(children.into_boxed_slice()))
                }
                _ => StaticPoolElementKind::Feature(self.read_str(strings)),
            }
        '''),
        ("get", "pub fn get(name: &str) -> Option<&'static Self>", '''
            let stripped = name.strip_prefix("minecraft:").unwrap_or(name);
            let pools = DECODED_TEMPLATE_POOLS.pools;
            pools.binary_search_by_key(&stripped, |pool| {
                pool.id.strip_prefix("minecraft:").unwrap_or(pool.id)
            }).ok().map(|idx| &pools[idx])
        '''),
    )
    for name, signature, expected in expected_methods:
        method = re.search(r"^    " + re.escape(signature) + r" \{(.*?)^    \}\s*$",
                           source, re.M | re.S)
        if method is None or source.count(signature) != 1 or compact(method[1]) != compact(expected):
            raise ValueError(f"invalid pinned engine template pool {name} path")
    decoder = re.search(r"^static DECODED_TEMPLATE_POOLS: LazyLock<DecodedTemplatePools> = LazyLock::new\(\|\| \{"
                        r"(.*?)^\}\);\s*$", source, re.M | re.S)
    expected_decoder = '''
        let mut decoder = flate2::read::GzDecoder::new(TEMPLATE_POOLS_BIN_GZ);
        let mut raw = Vec::new();
        decoder.read_to_end(&mut raw).expect("corrupt embedded template_pools.bin.gz");
        let mut cur = PoolCursor::new(&raw);
        let str_count = cur.read_u32() as usize;
        let blob_len = cur.read_u32() as usize;
        let mut str_lens = Vec::with_capacity(str_count);
        for _ in 0..str_count { str_lens.push(usize::from(cur.read_u16())); }
        let blob_str = std::str::from_utf8(cur.read_bytes(blob_len))
            .expect("invalid UTF-8 in template_pools.bin.gz");
        let leaked_blob: &'static str = Box::leak(blob_str.to_owned().into_boxed_str());
        let mut strings = Vec::with_capacity(str_count);
        let mut offset = 0usize;
        for len in str_lens { strings.push(&leaked_blob[offset..offset + len]); offset += len; }
        let pool_count = cur.read_u32() as usize;
        let mut pools = Vec::with_capacity(pool_count);
        let mut all_names = Vec::with_capacity(pool_count);
        for _ in 0..pool_count {
            let id = cur.read_str(&strings);
            let fallback = cur.read_str(&strings);
            let elem_len = usize::from(cur.read_u16());
            let mut elements = Vec::with_capacity(elem_len);
            for _ in 0..elem_len {
                let weight = cur.read_u32();
                let projection = match cur.read_u8() {
                    0 => TemplatePoolProjection::Rigid,
                    _ => TemplatePoolProjection::TerrainMatching,
                };
                let kind = cur.read_kind(&strings);
                elements.push(StaticPoolElement { weight, projection, kind, });
            }
            all_names.push(id);
            pools.push(StaticTemplatePool {
                id, fallback, elements: Box::leak(elements.into_boxed_slice()),
            });
        }
        DecodedTemplatePools {
            pools: Box::leak(pools.into_boxed_slice()),
            all_names: Box::leak(all_names.into_boxed_slice()),
        }
    '''
    if (decoder is None or compact(decoder[1]) != compact(expected_decoder)
            or re.search(r'^static TEMPLATE_POOLS_BIN_GZ: &\[u8\] = include_bytes!\("template_pools\.bin\.gz"\);\s*$',
                         source, re.M) is None
            or re.search(r"^pub fn get_template_pool\(name: &str\) -> Option<&'static StaticTemplatePool> \{"
                         r"\s*StaticTemplatePool::get\(name\)\s*\}\s*$", source, re.M) is None):
        raise ValueError("invalid pinned engine template pool decoder")
    try:
        unzip = zlib.decompressobj(16 + zlib.MAX_WBITS)
        data = unzip.decompress(compressed, MAX_BATCH + 1)
    except zlib.error as error:
        raise ValueError("invalid pinned engine template pool archive") from error
    if not unzip.eof or unzip.unused_data or unzip.unconsumed_tail or not 12 <= len(data) <= MAX_BATCH:
        raise ValueError("invalid pinned engine template pool archive")
    cursor = 0

    def take(size):
        nonlocal cursor
        if not 0 <= size <= len(data) - cursor:
            raise ValueError("invalid pinned engine template pool archive")
        start = cursor
        cursor += size
        return data[start:cursor]

    def u8():
        return take(1)[0]

    def u16():
        return struct.unpack("<H", take(2))[0]

    def u32():
        return struct.unpack("<I", take(4))[0]

    string_count, blob_len = u32(), u32()
    if not 0 < string_count <= 65536:
        raise ValueError("invalid pinned engine template pool archive")
    lengths = [u16() for _ in range(string_count)]
    if sum(lengths) != blob_len:
        raise ValueError("invalid pinned engine template pool archive")
    blob, strings, offset = take(blob_len), [], 0
    for length in lengths:
        strings.append(blob[offset:offset + length].decode("utf-8"))
        offset += length

    def read_str():
        index = u16()
        if index >= len(strings):
            raise ValueError("invalid pinned engine template pool string index")
        return strings[index]

    nodes = 0

    def read_kind(depth):
        nonlocal nodes
        nodes += 1
        if nodes > 65536 or depth > 32:
            raise ValueError("pinned engine template pool shape exceeds limits")
        kind = u8()
        if kind == 0:
            return
        if kind == 1:
            read_str()
            read_str()
            if u8() not in (0, 1):
                raise ValueError("invalid pinned engine template pool legacy flag")
        elif kind == 2:
            for _ in range(u16()):
                read_kind(depth + 1)
        elif kind == 3:
            read_str()
        else:
            raise ValueError("invalid pinned engine template pool element kind")

    pool_count = u32()
    if not 0 < pool_count <= 65536:
        raise ValueError("invalid pinned engine template pool archive")
    pools = {}
    for _ in range(pool_count):
        name, fallback, count = read_str(), read_str(), u16()
        qualified = key(name)
        key(fallback)
        if qualified in pools or (":" in qualified and not qualified.startswith("minecraft:")):
            raise ValueError("invalid pinned engine template pool name")
        total = 0
        for _ in range(count):
            weight = u32()
            total += weight
            if weight <= 0 or total > MAX_NATIVE_I32 or u8() not in (0, 1):
                raise ValueError("invalid pinned engine template pool weight/projection")
            read_kind(0)
        pools[qualified] = count
    if cursor != len(data) or list(pools) != sorted(pools):
        raise ValueError("invalid pinned engine template pool archive")
    digest = hashlib.sha256(hashlib.sha256(source_raw).digest()
                            + hashlib.sha256(loader_raw).digest() + compressed).hexdigest()
    return pools, digest

def native_pool_path(path):
    prefix = "minecraft/worldgen/template_pool/"
    if path.startswith(prefix) and path.endswith(".json"):
        name = key("minecraft:" + path[len(prefix):-len(".json")])
        if resource(POOL, name) == path:
            return name
    return None


def engine_pool_digest(path, registry):
    name = native_pool_path(path)
    pools, digest = registry
    if name is None or name not in pools:
        raise ValueError(f"unavailable engine resource {path}")
    return digest


def native_trial_registry_details():
    """Read exact generated match arms and their actual named loot lookup sites."""
    asset = safe_path(ASSETS.parent / "crates/pumpkin-data/src/generated/trial_spawner.rs")
    if not asset.is_file() or not 0 < asset.stat().st_size <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine trial spawner registry")
    with asset.open("rb") as source:
        raw = source.read(MAX_TEMPLATE + 1)
    if not 0 < len(raw) <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine trial spawner registry")
    source = raw.decode("utf-8")

    def arms(signature, argument, target):
        # The generated source has one exact match table for each resolver.
        # Consume the whole arm list and fail closed on a new/unparsed shape.
        match = re.search(re.escape(signature) + r"\s*\{\s*match\s+" + argument
                          + r"\s*\{(.*?)\s*_\s*=>\s*None,\s*\}\s*\}", source, re.S)
        if match is None or source.count(signature) != 1:
            raise ValueError("invalid pinned engine trial spawner registry")
        pattern = re.compile(r'\s*"([a-z0-9_./-]+)"\s*\|\s*"minecraft:([a-z0-9_./-]+)"'
                             r"\s*=>\s*(?:\{\s*Some\(" + target + r"\)\s*\}\s*,?"
                             r"|Some\(" + target + r"\)\s*,)")
        offset, names = 0, {}
        body = match[1]
        while offset < len(body):
            arm = pattern.match(body, offset)
            if arm is None:
                if body[offset:].strip():
                    raise ValueError("invalid pinned engine trial spawner registry")
                break
            first, second, braced, plain = arm.groups()
            if first != second or first in names:
                raise ValueError("invalid pinned engine trial spawner registry")
            names[first] = braced or plain
            offset = arm.end()
        if not names:
            raise ValueError("invalid pinned engine trial spawner registry")
        return names

    modes = arms("pub fn get_trial_spawner_config(key: &str) -> Option<&'static TrialSpawnerConfigData>",
                 "key", r"&([A-Z0-9_]+)")
    full = arms("pub fn from_name(name: &str) -> Option<Self>", "name", r"Self::([A-Za-z0-9_]+)")
    def variant_arms(signature, target):
        # A full-key result is an enum variant, not the mode constant.
        # Consume each actual dispatch table and verify its exact association.
        match = re.search(re.escape(signature) + r"\s*\{\s*match\s+self\s*\{(.*?)\s*\}\s*\}",
                          source, re.S)
        if match is None or source.count(signature) != 1:
            raise ValueError("invalid pinned engine trial spawner registry")
        pattern = re.compile(r"\s*Self::([A-Za-z0-9_]+)\s*=>\s*" + target + r"\s*,")
        offset, names = 0, {}
        body = match[1]
        while offset < len(body):
            arm = pattern.match(body, offset)
            if arm is None:
                if body[offset:].strip():
                    raise ValueError("invalid pinned engine trial spawner registry")
                break
            variant, value = arm.groups()
            if variant in names:
                raise ValueError("invalid pinned engine trial spawner registry")
            names[variant] = value
            offset = arm.end()
        if not names:
            raise ValueError("invalid pinned engine trial spawner registry")
        return names

    canonical_names = variant_arms("pub const fn name(&self) -> &'static str", r'"([a-z0-9_./-]+)"')
    normal = variant_arms("pub const fn normal_config(&self) -> &'static TrialSpawnerConfigData",
                          r"&([A-Z0-9_]+)")
    ominous = variant_arms("pub const fn ominous_config(&self) -> &'static TrialSpawnerConfigData",
                           r"&([A-Z0-9_]+)")
    enum = re.search(r"^pub enum TrialSpawnerKey\s*\{([^{}]*)\}", source, re.M)
    if (enum is None or source.count("pub enum TrialSpawnerKey") != 1
            or not re.fullmatch(r"(?:\s*[A-Za-z0-9_]+\s*,)+\s*", enum[1])):
        raise ValueError("invalid pinned engine trial spawner registry")
    variants = re.findall(r"[A-Za-z0-9_]+", enum[1])
    declared = set(variants)
    constants = re.findall(r"^pub const ([A-Z0-9_]+): TrialSpawnerConfigData\s*=", source, re.M)
    if (len(variants) != len(declared) or len(full) != len(declared)
            or set(full.values()) != declared or set(canonical_names) != declared
            or set(normal) != declared or set(ominous) != declared
            or len(constants) != len(set(constants))
            or any(target not in constants for target in modes.values())
            or any(canonical_names[variant] != name
                   or modes.get(name + "/normal") != normal[variant]
                   or modes.get(name + "/ominous") != ominous[variant]
                   for name, variant in full.items())):
        raise ValueError("invalid pinned engine trial spawner registry")
    # Each exact compiled config constant can reference named reward and
    # equipment loot. Count all generated sites and refuse an unfamiliar
    # expression rather than silently miss a lookup. The engine's default
    # ominous item table is applied separately for the actual role.
    constants_body = re.findall(
        r"^pub const ([A-Z0-9_]+): TrialSpawnerConfigData\s*=\s*TrialSpawnerConfigData\s*\{(.*?)^ {0,4}\};\r?$",
        source, re.M | re.S)
    if len(constants_body) != len(constants) or {name for name, _ in constants_body} != set(constants):
        raise ValueError("invalid pinned engine trial spawner constants")
    loot = {}
    for name, body in constants_body:
        equipment_fields = re.findall(
            r'^\s*equipment_loot_table:\s*(?:None|Some\("([^"]+)"\))\s*,\s*$', body, re.M)
        reward_fields = re.findall(r'^\s*loot_table:\s*"([^"]+)"\s*,\s*$', body, re.M)
        item_fields = re.findall(
            r'^\s*items_to_drop_when_ominous:\s*(?:None|Some\("([^"]+)"\))\s*,\s*$', body, re.M)
        if (len(equipment_fields) != len(re.findall(r"\bWeightedSpawnData\s*\{", body))
                or len(reward_fields) != len(re.findall(r"\bWeightedLootTable\s*\{", body))
                or len(item_fields) != 1
                or len(equipment_fields) != body.count("equipment_loot_table:")
                or len(reward_fields) != len(re.findall(r"(?m)^\s*loot_table:", body))
                or body.count("items_to_drop_when_ominous:") != 1):
            raise ValueError("invalid pinned engine trial spawner loot fields")
        common = {key(value) for value in equipment_fields + reward_fields if value}
        items = key(item_fields[0]) if item_fields[0] else None
        loot[name] = (common, items)
    return full, modes, loot, hashlib.sha256(raw).hexdigest()


def native_trial_default_item_loot():
    """Bind the native fallback key separately from generated mode constants."""
    asset = safe_path(ASSETS.parent / "crates/pumpkin-core/src/block/entities/trial_spawner.rs")
    if not asset.is_file() or not 0 < asset.stat().st_size <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine trial spawner default loot")
    with asset.open("rb") as source:
        raw = source.read(MAX_TEMPLATE + 1)
    if not 0 < len(raw) <= MAX_TEMPLATE:
        raise ValueError("unavailable pinned engine trial spawner default loot")
    source = raw.decode("utf-8")
    names = re.findall(r'pub const DEFAULT_ITEMS_TO_DROP_WHEN_OMINOUS:\s*&\'static str\s*=\s*"([^"]+)";',
                       source)
    use = re.findall(r"\bconfig\s*\.items_to_drop_when_ominous\s*\.as_deref\(\)"
                     r"\s*\.unwrap_or\(TrialSpawnerConfig::DEFAULT_ITEMS_TO_DROP_WHEN_OMINOUS\)", source)
    if len(names) != 1 or len(use) != 1:
        raise ValueError("invalid pinned engine trial spawner default loot")
    return key(names[0]), hashlib.sha256(raw).hexdigest()


def native_trial_registry():
    """Return the existing public receipt shape with full source validation."""
    full, modes, _, digest = native_trial_registry_details()
    return set(full), set(modes), digest


def trial_named_targets(field, name, full, modes):
    namespace, path = key(name).split(":")
    if namespace != "minecraft":
        raise ValueError(f"trial spawner named config not in pinned engine registry: {name}")
    if field == "trial_full_config":
        if path not in full:
            raise ValueError(f"trial spawner full config not in pinned engine registry: {name}")
        return (path, path + "/normal", path + "/ominous"), ((path + "/normal", False), (path + "/ominous", True))
    # The native normal and ominous resolvers first try the exact mode,
    # then a full key's respective mode, then the corresponding suffix.
    ominous = field == "trial_ominous_config"
    suffix = "/ominous" if ominous else "/normal"
    if path in modes:
        return (path,), ((path, ominous),)
    if path in full or path + suffix in modes:
        return (path, path + suffix), ((path + suffix, ominous),)
    raise ValueError(f"trial spawner named mode not in pinned engine registry: {name}")


def indexed(release):
    # Old releases used structures/. Never stage a non-data member or guess which alias won.
    result = {}
    for kind, path in release.hashes:
        if kind != "other" or not path.startswith("data/") or not path.endswith(".nbt"):
            continue
        parts = path.split("/", 3)
        if len(parts) != 4 or parts[2] not in {"structures", "structure"}:
            continue
        target = canonical(f"{parts[1]}/structure/{parts[3]}")
        if target in result:
            raise ValueError(f"duplicate structure template {target}")
        result[target] = path
    return result


def inventory(release):
    """Cheap discovery for pack plans. Full graph traversal is opt-in."""
    sets, generators = [], defaultdict(list)
    for path, (value, _) in release.data.items():
        kind = path.split("/", 1)[1]
        if kind.startswith(SET + "/"):
            sets.append(path)
        elif kind.startswith(STRUCTURE + "/"):
            generator = value.get("type") if isinstance(value, dict) else None
            generators[generator if isinstance(generator, str) else "unknown"].append(path)
    if not sets:
        return None
    return dict(sets=sorted(sets), generators={k: sorted(v) for k, v in sorted(generators.items())},
                templates=sum(kind == "other" and path.startswith("data/") and path.endswith(".nbt")
                              and path.split("/", 3)[2:3] in (["structure"], ["structures"])
                              for kind, path in release.hashes))


def read_batch(names, frames):
    """The same framed source-file runner used for class analysis also accepts NBT."""
    rows = []
    result = defaultdict(list)
    for line in read_classes("ReadStructureRefs", frames):
        if line == "=":
            rows.append(dict(result))
            result.clear()
        else:
            kind, value = line.split(" ", 1)
            result[kind].append(value)
    return dict(zip(names, rows, strict=True))


def template_entries(archive, names):
    """Selected source names must remain exact and unambiguous on reopening."""
    names = set(names)
    result = {}
    for entry in archive.infolist():
        # ZipInfo.filename may truncate an embedded NUL; Release admitted
        # orig_filename. Do not let a changed member alias the frozen name.
        if entry.filename not in names:
            continue
        if entry.orig_filename != entry.filename or entry.filename in result:
            raise ValueError(f"ambiguous selected template member {entry.filename}")
        result[entry.filename] = entry
    return result


def read_templates(release, archive, source, targets, members):
    names, frames = [], bytearray()
    result = {}
    with reuse_registration_process():
        for path in sorted(targets):
            if path not in source:
                result[path] = {"review": ["missing template"]}
                continue
            info = members.get(source[path])
            if info is None:
                raise ValueError(f"template changed while reading {path}")
            if not 0 < info.file_size <= MAX_TEMPLATE:
                result[path] = {"review": ["empty template or above the 8 MiB host limit"]}
                continue
            if len(names) >= 512 or len(frames) + 4 + info.file_size > MAX_BATCH:
                result.update(read_batch(names, frames))
                names, frames = [], bytearray()
            raw = archive.read(info)
            if hashlib.sha256(raw).hexdigest() != release.hashes["other", source[path]]:
                raise ValueError(f"template changed while reading {path}")
            names.append(path)
            frames.extend(struct.pack(">I", len(raw)))
            frames.extend(raw)
        if names:
            result.update(read_batch(names, frames))
    return result


def entries(value):
    if not isinstance(value, list):
        raise ValueError("expected a list")
    return value


def obj(value):
    if not isinstance(value, dict):
        raise ValueError("expected an object")
    if value.keys() & CONDITIONS:
        raise ValueError("conditional data")
    return value


def weighted(rows, field, *, maximum=150, default=1, total_limit=None, total_label="structure-set",
             total_diagnostic=None):
    total = 0
    for row in entries(rows):
        weight = obj(row).get("weight", default)
        if type(weight) is not int or not 1 <= weight <= maximum:
            raise ValueError("invalid weight")
        if total_limit is not None:
            total += weight
            if total > total_limit:
                raise ValueError(total_diagnostic or f"{total_label} total weight exceeds signed 32-bit range")
        yield row.get(field)


def rule_probability(value, label="rule"):
    # JSON booleans are not serde f32, and NaN fails the range comparison.
    if type(value) not in (int, float) or not 0 <= value <= 1:
        raise ValueError(f"invalid {label} probability")


def rule_state(value):
    """Validate raw state shape without claiming registry/property resolution."""
    if isinstance(value, str):
        key(value)
        return
    state = obj(value)
    ids = [field for field in ("id", "Name") if field in state]
    property_fields = [field for field in ("properties", "Properties") if field in state]
    if len(ids) != 1 or len(property_fields) > 1:
        raise ValueError("ambiguous or missing rule state ID/properties")
    key(state[ids[0]])
    if property_fields:
        properties = obj(state[property_fields[0]])
        if any(not isinstance(value, str) for value in properties.values()):
            raise ValueError("invalid rule state properties")


def rule_test(value):
    predicate = obj(value)
    kind = key(predicate.get("predicate_type"))
    if kind == "minecraft:always_true":
        return
    if kind in ("minecraft:block_match", "minecraft:random_block_match"):
        key(predicate.get("block"))
    elif kind in ("minecraft:blockstate_match", "minecraft:random_blockstate_match"):
        block, state = predicate.get("block"), predicate.get("block_state")
        if (block is None) == (state is None):
            raise ValueError("rule state predicate requires exactly one block or block_state")
        if block is not None:
            key(block)
        else:
            rule_state(state)
    elif kind == "minecraft:tag_match":
        tag = predicate.get("tag")
        key(tag.removeprefix("#") if isinstance(tag, str) else tag)
    else:
        raise ValueError(f"unsupported rule predicate {kind}")
    if kind in ("minecraft:random_block_match", "minecraft:random_blockstate_match"):
        rule_probability(predicate.get("probability"))


def position_rule_test(value):
    predicate = obj(value)
    kind = key(predicate.get("predicate_type"))
    if kind == "minecraft:always_true":
        allowed = {"predicate_type"}
    elif kind in ("minecraft:linear_pos", "minecraft:axis_aligned_linear_pos"):
        allowed = {"predicate_type", "min_dist", "max_dist", "min_chance", "max_chance"}
        if kind == "minecraft:axis_aligned_linear_pos":
            allowed.add("axis")
    else:
        # The native lenient deserializer treats invalid input as an absent
        # predicate (AlwaysTrue). Report the loss rather than certifying it.
        raise ValueError(f"unsupported position rule predicate {kind}")
    # RawPosRuleTest also ignores unknown fields, including misspelled optional
    # bounds/chances. Do not accept a silently defaulted predicate as reviewed.
    if predicate.keys() - allowed:
        raise ValueError("unsupported position rule fields")
    if kind == "minecraft:always_true":
        return
    lower, upper = (predicate.get(field, 0) for field in ("min_dist", "max_dist"))
    if any(type(distance) is not int or not -MAX_NATIVE_I32 - 1 <= distance <= MAX_NATIVE_I32
           for distance in (lower, upper)) or upper - lower > MAX_NATIVE_I32:
        raise ValueError("invalid position rule distance range")
    for field in ("min_chance", "max_chance"):
        rule_probability(predicate.get(field, 0))
    if kind == "minecraft:axis_aligned_linear_pos":
        axis = predicate.get("axis", "y")
        if not isinstance(axis, str) or axis.lower() not in ("x", "y", "z"):
            raise ValueError("invalid position rule axis")


def processor_rule(value):
    rule = obj(value)
    if "input_predicate" not in rule or "output_state" not in rule:
        raise ValueError("rule requires input_predicate and output_state")
    rule_test(rule["input_predicate"])
    rule_state(rule["output_state"])
    if rule.get("location_predicate") is not None:
        rule_test(rule["location_predicate"])
    if rule.get("position_predicate") is not None:
        position_rule_test(rule["position_predicate"])
    if (modifier := rule.get("block_entity_modifier")) is not None:
        action = key(obj(modifier).get("type"))
        if action == "minecraft:append_loot":
            yield LOOT, modifier.get("loot_table")
        elif action not in {"minecraft:clear", "minecraft:passthrough"}:
            raise ValueError(f"review block entity modifier {action}")


def native_i32(value, label):
    if type(value) is not int or not -MAX_NATIVE_I32 - 1 <= value <= MAX_NATIVE_I32:
        raise ValueError(f"invalid {label}")
    return value


def provider_field(row, field, alias):
    fields = [name for name in (field, alias) if name in row]
    if len(fields) != 1:
        raise ValueError(f"integer provider requires exactly one {field}/{alias}")
    return row[fields[0]]


def processor_int_provider(value, depth=0):
    """Trace native IntProvider shapes and refuse unsafe signed draw bounds."""
    if type(value) is int:
        native_i32(value, "processor integer provider")
        return
    if depth >= 32:
        raise ValueError("processor integer provider exceeds nesting limit")
    provider = obj(value)
    # Unlike the processor types, NormalIntProvider supports only namespaced names.
    kind = provider.get("type")
    if not isinstance(kind, str):
        raise ValueError("invalid processor integer provider type")
    if kind == "minecraft:constant":
        native_i32(provider.get("value"), "processor integer constant")
        return
    if kind == "minecraft:weighted_list":
        rows = entries(provider.get("distribution"))
        if not rows:
            raise ValueError("empty processor weighted distribution")
        for child in weighted(rows, "data", maximum=MAX_NATIVE_I32, default=None,
                              total_limit=MAX_NATIVE_I32, total_label="processor integer provider"):
            processor_int_provider(child, depth + 1)
        return
    ranged = {"minecraft:uniform", "minecraft:biased_to_bottom", "minecraft:very_biased_to_bottom",
              "minecraft:clamped", "minecraft:trapezoid", "minecraft:clamped_normal"}
    if kind not in ranged:
        raise ValueError(f"unsupported processor integer provider {kind}")
    low, high = (
        (provider_field(provider, "min_inclusive", "min"),
         provider_field(provider, "max_inclusive", "max"))
        if kind == "minecraft:trapezoid"
        else (provider.get("min_inclusive"), provider.get("max_inclusive"))
    )
    low, high = native_i32(low, "processor provider minimum"), native_i32(high, "processor provider maximum")
    if low > high:
        raise ValueError("inverted processor provider range")
    if kind in {"minecraft:uniform", "minecraft:biased_to_bottom", "minecraft:very_biased_to_bottom",
                "minecraft:trapezoid"} and high - low + 1 > MAX_NATIVE_I32:
        raise ValueError("processor provider inclusive draw exceeds signed 32-bit range")
    if kind == "minecraft:very_biased_to_bottom":
        # The current native sampler ignores the stored inner parameter
        # and always uses the default number of nested draws.
        if native_i32(provider.get("inner", 1), "processor provider inner") != 1:
            raise ValueError("review unsupported processor provider inner")
    elif kind == "minecraft:trapezoid":
        plateau = native_i32(provider.get("plateau"), "processor provider plateau")
        if plateau < 0 or (plateau == 0 and low == -MAX_NATIVE_I32 - 1):
            raise ValueError("invalid processor provider plateau")
    elif kind == "minecraft:clamped":
        processor_int_provider(provider.get("source"), depth + 1)
    elif kind == "minecraft:clamped_normal":
        # Numeric parameters must be representable by native f32.
        mean, deviation = provider.get("mean"), provider.get("deviation")
        f32_max = 3.4028234663852886e38
        if (type(mean) not in (int, float) or not -f32_max <= mean <= f32_max
                or type(deviation) not in (int, float) or not 0 <= deviation <= f32_max):
            raise ValueError("invalid clamped normal processor provider parameters")


def processor_tag(value):
    key(value.removeprefix("#") if isinstance(value, str) else value)


def processor_scalar_fields(kind, processor):
    if kind == "minecraft:block_rot":
        rule_probability(processor.get("integrity"), "processor integrity")
        blocks = processor.get("rottable_blocks")
        if blocks is not None:
            if isinstance(blocks, str):
                processor_tag(blocks)
            else:
                for block in entries(blocks):
                    key(block)
    elif kind == "minecraft:block_age":
        rule_probability(processor.get("mossiness"), "processor mossiness")
    elif kind == "minecraft:block_ignore":
        for state in entries(processor.get("blocks")):
            rule_state(state)
    elif kind == "minecraft:gravity":
        heightmap = processor.get("heightmap", "WORLD_SURFACE_WG")
        if heightmap not in ("WORLD_SURFACE_WG", "WORLD_SURFACE", "OCEAN_FLOOR_WG", "OCEAN_FLOOR",
                             "MOTION_BLOCKING", "MOTION_BLOCKING_NO_LEAVES"):
            # The native converter silently substitutes WORLD_SURFACE_WG.
            raise ValueError("unsupported processor heightmap")
        offset = native_i32(processor.get("offset", 0), "processor gravity offset")
        if not -MAX_STRUCTURE_GRAVITY_OFFSET <= offset <= MAX_STRUCTURE_GRAVITY_OFFSET:
            raise ValueError("review processor gravity offset outside bounded vertical reach")
    elif kind == "minecraft:protected_blocks":
        processor_tag(processor.get("value"))
    elif kind == "moddedmc:position_loot_seed":
        key(processor.get("block"))
    elif kind == "minecraft:capped":
        processor_int_provider(provider_field(processor, "limit", "value"))


def processors(value):
    # A named processor-list resource is a definition, not another reference.
    if isinstance(value, str):
        raise ValueError("processor-list definition must be an object or array")
    if isinstance(value, dict):
        value = obj(value).get("processors")
    for processor in entries(value):
        capped_count = 0
        while True:
            kind = key(obj(processor).get("processor_type"))
            if kind == "moddedmc:position_loot_seed":
                processor_scalar_fields(kind, processor)
                break
            if not kind.startswith("minecraft:") or kind[10:] not in PROCESSORS:
                raise ValueError(f"custom processor {kind}")
            if kind == "minecraft:capped":
                capped_count += 1
                if capped_count > MAX_CAPPED_CHAIN:
                    raise ValueError("review capped processor delegate nesting limit")
            processor_scalar_fields(kind, processor)
            if kind == "minecraft:rule":
                for rule in entries(processor.get("rules")):
                    yield from processor_rule(rule)
            if kind != "minecraft:capped":
                break
            processor = processor.get("delegate")
            delegate_kind = key(obj(processor).get("processor_type"))
            # Engine #612 preserves nested cap slots when an exhausted cap
            # skips its delegate. The adopted native path supports bounded
            # nested cap chains; validate each provider and terminal processor.
            # Gravity still executes only in the top-level template loop.
            if delegate_kind == "minecraft:gravity":
                raise ValueError(f"review unsupported capped delegate {delegate_kind}")


def pool_processors(value):
    """Raw pool elements support a named list or only an empty inline object."""
    if isinstance(value, str):
        yield PROCESSOR, value
    elif isinstance(value, dict):
        row = obj(value)
        if set(row) != {"processors"}:
            raise ValueError("invalid inline pool processor reference")
        if entries(row["processors"]):
            # RawPoolElement::single currently discards nonempty inline lists
            # (debug-asserting they are empty). Do not stage lost behavior.
            raise ValueError("nonempty inline pool processors require a named processor list")
    else:
        raise ValueError("invalid pool processor reference")


def elements(row, *, nested=False, list_depth=0):
    kind = key(obj(row).get("element_type"))
    if kind == "minecraft:empty_pool_element":
        return
    if row.get("projection") not in ("rigid", "terrain_matching"):
        raise ValueError("unsupported projection")
    if kind == "minecraft:list_pool_element":
        children = entries(row.get("elements"))
        if not children:
            # An empty list has no resolvable template in native placement.
            # Preserve the explicit empty-pool-element form instead.
            raise ValueError("review empty Jigsaw list element")
        if list_depth >= MAX_JIGSAW_LIST_DEPTH:
            raise ValueError("review Jigsaw list nesting limit")
        for child in children:
            yield from elements(child, nested=True, list_depth=list_depth + 1)
    elif kind in {"minecraft:single_pool_element", "minecraft:legacy_single_pool_element"}:
        yield TEMPLATE, row.get("location")
        yield from pool_processors(row.get("processors"))
    elif kind == "minecraft:feature_pool_element":
        # Native template traversal walks list children but intentionally
        # skips Feature leaves. The separate feature placement callback
        # recognizes only a direct PoolElementKind::Feature.
        if nested:
            raise ValueError("review unsupported feature nested in Jigsaw list")
        if not key(row.get("feature")).startswith("minecraft:"):
            raise ValueError(f"custom pool feature {row['feature']}")
        yield FEATURE, row["feature"]
    else:
        raise ValueError(f"custom pool element {kind}")


def nested_loot(value):
    if isinstance(value, list):
        for child in value:
            yield from nested_loot(child)
    elif isinstance(value, dict):
        # Loot entries and functions legitimately have vanilla conditions.
        if value.keys() & (CONDITIONS - {"conditions"}):
            raise ValueError("conditional loot data")
        if value.get("type") in ("minecraft:loot_table", "loot_table"):
            target = value.get("value", value.get("name"))
            if not isinstance(target, dict):
                yield LOOT, target
        for child in value.values():
            yield from nested_loot(child)


def loot_kind(value):
    # The native dynamic loot parser admits the short spelling too.
    kind = value.get("type", value.get("condition", value.get("function")))
    return kind.removeprefix("minecraft:") if isinstance(kind, str) else ""


def predicate_reference(name, depth, receipt):
    if receipt is not None:
        path = resource(PREDICATE, name)
        references = receipt["references"]
        # The named condition is parsed at depth+1, including the local
        # composite prefix. Multiple references keep their deepest entry.
        references[path] = max(references.get(path, 0), depth + 1)
    return PREDICATE, name


def predicate_dependencies(value, depth=0, *, receipt=None):
    """Trace the named condition forms the dynamic loot parser resolves."""
    if depth >= MAX_LOOT_CONDITION_DEPTH:
        raise ValueError("loot predicate nesting exceeds native condition limit")
    if receipt is not None:
        receipt["local"] = max(receipt["local"], depth)
    if isinstance(value, str):
        yield predicate_reference(value, depth, receipt)
        return
    if isinstance(value, list):
        for child in value:
            yield from predicate_dependencies(child, depth + 1, receipt=receipt)
        return
    if not isinstance(value, dict):
        raise ValueError("invalid loot condition")
    if value.keys() & (CONDITIONS - {"conditions"}):
        raise ValueError("conditional loot predicate data")
    kind = loot_kind(value)
    if kind == "reference":
        yield predicate_reference(value.get("name"), depth, receipt)
    elif kind in ("all_of", "any_of"):
        for term in entries(value.get("terms")):
            yield from predicate_dependencies(term, depth + 1, receipt=receipt)
    elif kind == "inverted":
        yield from predicate_dependencies(value.get("term"), depth + 1, receipt=receipt)
    # Other native condition types have their own leaf payloads. This is
    # dependency tracing, not full condition or registry semantic validation.


def loot_predicate_sites(table, *, receipt=None):
    """Walk actual pool, entry and function condition positions, not item data."""
    def conditions(node):
        fields = [field for field in ("condition", "conditions") if field in node]
        if len(fields) > 1:
            raise ValueError("ambiguous loot condition fields")
        if fields:
            yield from predicate_dependencies(node[fields[0]], receipt=receipt)

    def functions(node):
        fields = [field for field in ("modifier", "functions") if field in node]
        if len(fields) > 1:
            raise ValueError("ambiguous loot function fields")
        if fields:
            value = node[fields[0]]
            rows = value if isinstance(value, list) else [value]
            for function in rows:
                if isinstance(function, dict):
                    yield from conditions(function)

    def visit_entry(entry):
        if not isinstance(entry, dict):
            raise ValueError("invalid loot entry")
        yield from conditions(entry)
        yield from functions(entry)
        kind = loot_kind(entry)
        if kind in ("alternatives", "group", "sequence"):
            for child in entries(entry.get("children", [])):
                yield from visit_entry(child)
        elif kind == "loot_table":
            inline = entry.get("value", entry.get("name"))
            if isinstance(inline, dict):
                yield from visit_table(inline)

    def visit_table(value):
        if not isinstance(value, dict):
            raise ValueError("invalid loot table")
        yield from functions(value)
        for pool in entries(value.get("pools", [])):
            if not isinstance(pool, dict):
                raise ValueError("invalid loot pool")
            yield from conditions(pool)
            yield from functions(pool)
            for entry in entries(pool.get("entries", [])):
                yield from visit_entry(entry)

    yield from visit_table(table)


def excessive_predicate_depth(receipts):
    """Longest known condition depth, weighted across named local files.

    Each loot condition starts at zero. Named lookups enter at depth+1
    after any local composite prefix. Process the acyclic portion from
    leaves back to parents, once per resource; cycles already require
    separate review. Hashed opaque engine leaves count their entry depth,
    not unknown contents beyond that entry.
    """
    parents = defaultdict(list)
    remaining, depths = {}, {}
    for path, receipt in receipts.items():
        remaining[path] = 0
        depths[path] = receipt["local"]
        for target, offset in receipt["references"].items():
            if target in receipts:
                parents[target].append((path, offset))
                remaining[path] += 1
            else:
                depths[path] = max(depths[path], offset)
    ready = [path for path, count in remaining.items() if count == 0]
    excessive = set()
    while ready:
        resolved = ready.pop()
        if depths[resolved] >= MAX_LOOT_CONDITION_DEPTH:
            excessive.add(resolved)
        for parent, offset in parents[resolved]:
            depths[parent] = max(depths[parent], offset + max(0, depths[resolved]))
            remaining[parent] -= 1
            if remaining[parent] == 0:
                ready.append(parent)
    return excessive


def alias_id(value):
    try:
        return key(value)
    except ValueError as error:
        raise ValueError(f"invalid pool alias ID: {error}") from error


def spend_alias_work(budget, amount):
    budget[0] -= amount
    if budget[0] < 0:
        raise ValueError("pool alias expansion exceeds work limit")


def weighted_alias_choices(value, budget):
    rows = entries(value)
    if not rows:
        raise ValueError("empty weighted pool alias choices")
    spend_alias_work(budget, len(rows))
    total = 0
    for row in rows:
        row = obj(row)
        if set(row) != {"data", "weight"}:
            raise ValueError("invalid weighted pool alias choice")
        weight = row["weight"]
        if type(weight) is not int or not 1 <= weight <= MAX_NATIVE_I32:
            raise ValueError("invalid weighted pool alias weight")
        total += weight
        if total > MAX_NATIVE_I32:
            raise ValueError("weighted pool alias total exceeds signed 32-bit range")
        yield row["data"]


def alias_binding_choices(row, depth, budget):
    if depth >= MAX_ALIAS_DEPTH:
        raise ValueError("pool alias binding exceeds depth limit")
    spend_alias_work(budget, 1)
    row = obj(row)
    kind = row.get("type")
    if kind == "minecraft:direct":
        if set(row) != {"type", "alias", "target"}:
            raise ValueError("invalid direct pool alias binding")
        return [{alias_id(row["alias"]): alias_id(row["target"])}]
    if kind == "minecraft:random":
        if set(row) != {"type", "alias", "targets"}:
            raise ValueError("invalid random pool alias binding")
        alias = alias_id(row["alias"])
        targets = set()
        for target in weighted_alias_choices(row["targets"], budget):
            targets.add(alias_id(target))
            if len(targets) > MAX_ALIAS_CONTEXTS:
                raise ValueError("pool alias expansion exceeds context limit")
        return [{alias: target} for target in sorted(targets)]
    if kind == "minecraft:random_group":
        if set(row) != {"type", "groups"}:
            raise ValueError("invalid random-group pool alias binding")
        options = {}
        for group in weighted_alias_choices(row["groups"], budget):
            for choice in expand_alias_bindings(group, depth + 1, budget):
                options[tuple(sorted(choice.items()))] = choice
                if len(options) > MAX_ALIAS_CONTEXTS:
                    raise ValueError("pool alias expansion exceeds context limit")
        return list(options.values())
    raise ValueError("review unsupported pool alias binding")


def expand_alias_bindings(bindings, depth, budget):
    """Enumerate selected maps, keeping the bindings in each chosen group together."""
    contexts = [{}]
    for binding in entries(bindings):
        options = alias_binding_choices(binding, depth, budget)
        count = len(contexts) * len(options)
        if count > MAX_ALIAS_CONTEXTS:
            raise ValueError("pool alias expansion exceeds context limit")
        spend_alias_work(budget, count)
        if len(options) == 1:
            # Direct bindings do not copy a growing map on every append.
            additions = options[0]
            spend_alias_work(budget, len(contexts) * len(additions))
            for current in contexts:
                duplicate = current.keys() & additions.keys()
                if duplicate:
                    raise ValueError(f"duplicate selected pool alias {min(duplicate)}")
                current.update(additions)
            continue
        spend_alias_work(budget, len(options) * sum(map(len, contexts))
                         + len(contexts) * sum(map(len, options)))
        combined = {}
        for current in contexts:
            for additions in options:
                duplicate = current.keys() & additions.keys()
                if duplicate:
                    raise ValueError(f"duplicate selected pool alias {min(duplicate)}")
                result = current | additions
                combined[tuple(sorted(result.items()))] = result
        contexts = list(combined.values())
    return contexts


def terminal_aliases(bindings):
    # Compress selected finite chains once, without recursive alias lookup.
    terminal = {}
    for alias in bindings:
        path, seen = [], set()
        current = alias
        while current in bindings and current not in terminal:
            if current in seen:
                raise ValueError(f"cyclic selected pool alias {current}")
            seen.add(current)
            path.append(current)
            current = bindings[current]
        current = terminal.get(current, current)
        terminal.update((name, current) for name in path)
    return tuple(sorted(terminal.items()))


def pool_alias_contexts(structure):
    """All bounded possible native alias maps, not a sampled RNG choice."""
    structure = obj(structure)
    budget = [MAX_ALIAS_EXPANSIONS]
    contexts = expand_alias_bindings(structure.get("pool_aliases", []), 0, budget)
    resolved = set()
    for bindings in contexts:
        spend_alias_work(budget, len(bindings))
        resolved.add(terminal_aliases(bindings))
    return tuple(sorted(resolved))


def raw_placement_metadata(placement):
    # Native salt deserialization deliberately matches Gson intValue:
    # read an i64 and reinterpret the low 32 bits as a nonnegative i32.
    # Do not truncate or rewrite the source bytes here.
    salt = placement.get("salt")
    if type(salt) is not int or not -(1 << 63) <= salt < (1 << 63) or salt & (1 << 31):
        raise ValueError("invalid raw structure placement salt")
    if "locate_offset" in placement:
        offset = entries(placement["locate_offset"])
        if len(offset) != 3 or any(type(value) is not int or not -16 <= value <= 16 for value in offset):
            raise ValueError("invalid structure locate_offset")
    method = placement.get("frequency_reduction_method")
    if method is not None and method not in ("default", "legacy_type_1", "legacy_type_2", "legacy_type_3"):
        raise ValueError("unsupported structure frequency reduction method")
    frequency = placement.get("frequency")
    if frequency is not None and (type(frequency) not in (int, float) or not 0 <= frequency <= 1):
        raise ValueError("invalid structure placement frequency")
    spread = placement.get("spread_type")
    if spread is not None and spread not in ("linear", "triangular"):
        raise ValueError("unsupported random-spread distribution")


def raw_vertical_anchor(value):
    if type(value) is int:
        kind, coordinate = "absolute", value
    else:
        anchor = obj(value)
        names = [name for name in ("absolute", "above_bottom", "below_top", "relative_to_sea_level")
                 if name in anchor]
        if len(names) != 1:
            raise ValueError("ambiguous or missing vertical anchor")
        kind = names[0]
        coordinate = anchor[kind]
    if type(coordinate) is not int or not -(1 << 15) <= coordinate < (1 << 15):
        raise ValueError("invalid native i16 vertical anchor")
    return kind, coordinate


def raw_height_provider(value):
    if type(value) is int:
        raw_vertical_anchor(value)
        return
    provider = obj(value)
    kind = provider.get("type")
    if kind is None:
        raw_vertical_anchor(provider)
        return
    kind = key(kind)
    if kind == "minecraft:constant":
        raw_vertical_anchor(provider.get("value"))
        return
    if kind not in ("minecraft:uniform", "minecraft:trapezoid", "minecraft:very_biased_to_bottom"):
        raise ValueError(f"unsupported structure height provider {kind}")
    low_kind, low = raw_vertical_anchor(provider.get("min_inclusive"))
    high_kind, high = raw_vertical_anchor(provider.get("max_inclusive"))
    # Same-kind anchors share the dimension base, so their order is known.
    # below_top resolves as top - offset; every other anchor increases with
    # its offset. Native silently returns the minimum for an inverted range.
    # Mixed anchor kinds still depend on the actual generating dimension.
    if low_kind == high_kind and (low < high if low_kind == "below_top" else low > high):
        raise ValueError("inverted structure height range")
    if kind == "minecraft:trapezoid":
        if (plateau := provider.get("plateau")) is not None:
            if native_i32(plateau, "structure height plateau") < 0:
                raise ValueError("negative structure height plateau")
    elif kind == "minecraft:very_biased_to_bottom":
        if (inner := provider.get("inner")) is not None:
            # Native stores a NonZero<u32>, casts it to i32 in the sampler,
            # then computes max_y - min_y - inner + 1. Reserve enough
            # signed range for any native i16 anchor / i8 min_y / u16 height
            # combination. This is conservative input review, not a Java
            # codec maximum or a dimension-specific placement assertion.
            if type(inner) is not int or not 1 <= inner <= MAX_NATIVE_I32 - (1 << 18):
                raise ValueError("review unsupported structure height inner")


def spawn_count_alias(entry, field, legacy):
    names = [name for name in (field, legacy) if name in entry]
    if len(names) > 1:
        raise ValueError("ambiguous structure spawn count alias")
    return entry[names[0]] if names else None


def raw_structure_spawn(entry):
    row = obj(entry)
    key(row.get("type"))
    weight = row.get("weight")
    if type(weight) is not int or not 1 <= weight <= MAX_NATIVE_I32:
        raise ValueError("invalid structure spawn weight")
    old_low = spawn_count_alias(row, "min_count", "minCount")
    old_high = spawn_count_alias(row, "max_count", "maxCount")
    count = row.get("count")
    if count is None:
        low = 1 if old_low is None else old_low
        high = 1 if old_high is None else old_high
    else:
        # Native prefers count and otherwise defaults legacy endpoints
        # independently. Refuse ambiguous or malformed authored intent.
        if old_low is not None or old_high is not None:
            raise ValueError("ambiguous modern and legacy structure spawn count")
        if type(count) is int:
            low = high = count
        else:
            count = obj(count)
            if (count.get("type") not in (None, "uniform", "minecraft:uniform")
                    or not {"min_inclusive", "max_inclusive"} & count.keys()):
                raise ValueError("unsupported structure spawn count provider")
            low = count.get("min_inclusive", 1)
            high = count.get("max_inclusive", low)
    # The native pack loop uses signed max-min and default-to-one conversion.
    # Keep the established port_spawns importer review bound (1..1024),
    # without claiming this is the native codec's maximum.
    if type(low) is not int or type(high) is not int or not 1 <= low <= high <= 1024:
        raise ValueError("review invalid or excessive structure spawn count")


def raw_structure_spawn_overrides(structure):
    categories = ("monster", "creature", "ambient", "axolotls", "underground_water_creature",
                  "water_creature", "water_ambient", "misc")
    for category, value in obj(structure.get("spawn_overrides", {})).items():
        if category not in categories:
            # Native conversion drops unknown categories.
            raise ValueError(f"unsupported structure spawn category {category}")
        override = obj(value)
        if override.get("bounding_box") not in ("piece", "full"):
            # Any non-piece string currently silently becomes Full.
            raise ValueError("unsupported structure spawn bounding box")
        for entry in entries(override.get("spawns")):
            raw_structure_spawn(entry)


def raw_jigsaw_metadata(structure):
    # The registry requires step; the generation entry point also requires
    # size, and clamps out-of-range depth rather than honoring it.
    steps = ("raw_generation", "lakes", "local_modifications", "underground_structures",
             "surface_structures", "strongholds", "underground_ores", "underground_decoration",
             "fluid_springs", "vegetal_decoration", "top_layer_modification")
    if structure.get("step") not in steps:
        raise ValueError("missing or unsupported structure generation step")
    size = structure.get("size")
    if type(size) is not int or not 0 <= size <= 20:
        raise ValueError("missing or unsupported Jigsaw depth")
    adaptation = structure.get("terrain_adaptation")
    if adaptation is not None and adaptation not in ("none", "beard_thin", "beard_box", "bury", "encapsulate"):
        raise ValueError("unsupported structure terrain adaptation")
    start_height, height = structure.get("start_height"), structure.get("height")
    if start_height is not None and height is not None:
        raise ValueError("ambiguous structure start_height and height")
    if (provider := start_height if start_height is not None else height) is not None:
        raw_height_provider(provider)
    # The native Jigsaw path currently uses only the presence of this
    # field with its world-surface sampler, not a caller-selected heightmap.
    if structure.get("project_start_to_heightmap") not in (None, "WORLD_SURFACE_WG"):
        raise ValueError("review unsupported Jigsaw start projection")
    if structure.get("liquid_settings") not in (None, "apply_waterlogging", "ignore_waterlogging"):
        raise ValueError("unsupported Jigsaw liquid setting")
    if (name := structure.get("start_jigsaw_name")) is not None:
        key(name)
    expansion = structure.get("use_expansion_hack")
    if expansion is not None and type(expansion) is not bool:
        raise ValueError("invalid Jigsaw expansion flag")
    if (distance := structure.get("max_distance_from_center")) is not None:
        if type(distance) is int:
            horizontal = vertical = distance
        else:
            axes = obj(distance)
            horizontal = axes.get("horizontal")
            vertical = axes.get("vertical", 4064)  # native MaxDistanceJson Y_SIZE
        # The engine refuses horizontal values >128. A vertical value
        # outside its default dimension reach requires explicit review
        # rather than certification of arbitrary coordinate arithmetic.
        if type(horizontal) is not int or not 0 <= horizontal <= 128:
            raise ValueError("unsupported horizontal Jigsaw range")
        if type(vertical) is not int or not 0 <= vertical <= 4064:
            raise ValueError("review vertical Jigsaw range outside safe admission")
    if (padding := structure.get("dimension_padding")) is not None:
        if type(padding) is not int or not 0 <= padding <= 4064:
            raise ValueError("review Jigsaw dimension padding outside safe admission")
    raw_structure_spawn_overrides(structure)
    # Native StructureStruct does not deserialize either placement predicate
    # field. Preserve the authored bytes but require review rather than certify
    # a structure whose terrain condition would be silently discarded.
    if any(structure.get(field) is not None for field in ("predicate", "predicates")):
        raise ValueError("review unsupported Jigsaw placement predicates")
    # The native reader deserializes the complete shared StructureStruct before
    # choosing a generator, including optional fields used by other types.
    # Preserve absent/null Options and ordinary typed values, but do not stage
    # a malformed ignored field that would prevent native deserialization.
    for field, allowed in (
            ("is_beached", (bool,)), ("mineshaft_type", (str,)), ("biome_temp", (str,)),
            ("cluster_probability", (int, float)), ("large_probability", (int, float))):
        value = structure.get(field)
        if value is not None and type(value) not in allowed:
            raise ValueError(f"review invalid shared structure field {field}")
    # setups is a defaulted Vec, not an Option. Only the absent/empty form is
    # admitted for Jigsaw; portal-specific setup contents require review.
    if "setups" in structure and structure["setups"] != []:
        raise ValueError("review unsupported Jigsaw setups")


def children(kind, value, *, known_optional, aliases=None, predicate_receipt=None):
    if kind == PROCESSOR:
        yield from processors(value)
        return
    if kind == PREDICATE:
        yield from predicate_dependencies(value, receipt=predicate_receipt)
        return
    obj(value)
    if kind == SET:
        placement = obj(value.get("placement"))
        if not value.get("structures"):
            raise ValueError("empty structure set")
        # The runtime StructureSetStruct requires an explicit u32 weight.
        # Its weighted order consumes a positive signed i32 aggregate, not
        # the Jigsaw pool's 1..150 element range.
        for name in weighted(value["structures"], "structure", maximum=MAX_SET_WEIGHT,
                             default=None, total_limit=MAX_SET_WEIGHT):
            yield STRUCTURE, name
        if placement.get("type") != "minecraft:random_spread":
            raise ValueError("custom structure placement or unsupported raw type")
        raw_placement_metadata(placement)
        # The native region calculation divides by spacing and passes
        # spacing - separation to a signed bounded RNG. Both JSON fields
        # must be i32 integers, with a positive divisor and a positive bound.
        spacing = placement.get("spacing")
        separation = placement.get("separation")
        if type(spacing) is not int or not 1 <= spacing <= MAX_NATIVE_I32:
            raise ValueError("invalid random-spread spacing")
        if type(separation) is not int or not 0 <= separation < spacing:
            raise ValueError("invalid random-spread separation")
        if (zone := placement.get("exclusion_zone")) is not None:
            zone = obj(zone)
            radius = native_i32(zone.get("chunk_count"), "structure exclusion radius")
            if radius < 0:
                raise ValueError("negative structure exclusion radius")
            if radius > MAX_STRUCTURE_EXCLUSION_RADIUS:
                raise ValueError("review structure exclusion radius above bounded admission")
            other = zone.get("other_set")
            # The runtime HolderSet accepts one ID or a list of literal IDs.
            # It does not resolve structure-set exclusion tags yet.
            selectors = other if isinstance(other, list) else [other]
            if len(selectors) > MAX_STRUCTURE_EXCLUSION_SELECTORS:
                raise ValueError("review structure exclusion selectors above bounded admission")
            seen = set()
            for name in selectors:
                if isinstance(name, str) and name.startswith("#"):
                    raise ValueError("review structure-set exclusion tag " + name)
                canonical_name = key(name)
                if canonical_name in seen:
                    raise ValueError("review duplicate structure exclusion selector " + canonical_name)
                seen.add(canonical_name)
                yield SET, name
    elif kind == STRUCTURE:
        generator = key(value.get("type"))
        if generator != "minecraft:jigsaw":
            raise ValueError(f"custom structure {generator}")
        raw_jigsaw_metadata(value)
        yield POOL, value.get("start_pool")
        if aliases is None:
            aliases = tuple(pair for context in pool_alias_contexts(value) for pair in context)
        # Include every selected terminal target, even if an opaque hashed
        # engine pool contains a connector we cannot inspect here.
        for target in sorted({target for _, target in aliases}):
            yield POOL, target
        biomes = value.get("biomes")
        for biome in biomes if isinstance(biomes, list) else [biomes]:
            # HolderSetJson only accepts literal strings. The optional-member
            # object form belongs to tag definitions, not this holder set.
            if not isinstance(biome, str):
                raise ValueError("invalid structure biome holder")
            if biome.startswith("#"):
                yield BIOME_TAG, biome[1:]
            else:
                yield BIOME, biome
    elif kind == BIOME_TAG:
        for member in entries(value.get("values")):
            name, required = tag_member(member)
            child, name = (BIOME_TAG, name[1:]) if name.startswith("#") else (BIOME, name)
            # "required: false" means absent may be ignored, not that a
            # known existing biome or nested tag has no effect on placement.
            if required or known_optional(child, name):
                yield child, name
    elif kind in {BIOME, FEATURE}:
        raise ValueError(f"review {kind} definition")
    elif kind == POOL:
        yield POOL, value.get("fallback")
        # Keep the explicit Jigsaw per-entry range and no implicit default.
        # The conservative expanded-count review limit also fits within the
        # native positive signed draw bound for any nonempty admitted pool.
        for entry in weighted(value.get("elements"), "element", default=None,
                              total_limit=MAX_JIGSAW_EXPANDED_WEIGHT,
                              total_diagnostic="review template-pool expanded weight above bounded admission"):
            yield from elements(entry)
    elif kind == TEMPLATE:
        for name in value.get("pool", ()):
            yield POOL, name
        for name in value.get("loot", ()):
            yield LOOT, name
    elif kind == LOOT:
        if not isinstance(value.get("pools", []), list):
            raise ValueError("invalid loot pools")
        yield from nested_loot(value)
        yield from loot_predicate_sites(value, receipt=predicate_receipt)


def cyclic_kind_dependencies(edges, kind):
    """Remove terminal local nodes until a same-kind cycle or its ancestor remains."""
    local = {path for path in edges if path.split("/", 1)[1].startswith(kind + "/")}
    outgoing = {path: {child for child, target_kind in edges[path].items()
                       if target_kind == kind and child in local}
                for path in local}
    parents = defaultdict(set)
    for path, dependencies in outgoing.items():
        for child in dependencies:
            parents[child].add(path)
    ready = [path for path, dependencies in outgoing.items() if not dependencies]
    while ready:
        resolved = ready.pop()
        for parent in parents[resolved]:
            outgoing[parent].remove(resolved)
            if not outgoing[parent]:
                ready.append(parent)
    return {path for path, dependencies in outgoing.items() if dependencies}


def cyclic_exclusions(edges):
    # Only structure-set exclusion dependencies must terminate; Jigsaw
    # pool/template cycles are ordinary and hashed engine leaves are opaque.
    return cyclic_kind_dependencies(edges, SET)


def inspect(release, *, port=None, patterns=(), package=None):
    """Bind the staged definitions (if supplied) to the exact upstream NBT bytes."""
    local = local_data(port) if port else None
    data = local if port else release.data
    source = indexed(release)

    def release_defines(path):
        # Include malformed or conflicting archive members: a present, invalid
        # override must not quietly fall through to an engine resource.
        return ("data", path) in release.hashes

    static_biomes = None
    static_biome_tags = None

    def static_biome_digest(path):
        nonlocal static_biomes, static_biome_tags
        candidate = native_biome_path(path)
        if candidate is None:
            return None
        kind, name = candidate
        if static_biomes is None:
            static_biomes = native_biome_registry()
        if kind == BIOME_TAG and static_biome_tags is None:
            static_biome_tags = native_biome_tag_registry(static_biomes)
        members, digest = static_biomes if kind == BIOME else static_biome_tags
        return digest if name in members else None

    def known_optional(kind, name):
        path = resource(kind, name)
        return (path in data or release_defines(path)
                or (path.startswith("minecraft/") and (VANILLA / path).is_file())
                or (kind in (BIOME, BIOME_TAG) and static_biome_digest(path) is not None))

    roots = sorted(p for p in data if p.split("/", 1)[1].startswith(SET + "/"))
    for pattern in patterns:
        if not any(fnmatch.fnmatchcase(root, pattern) for root in roots):
            raise ValueError(f"no structure set matched {pattern!r}")
    roots = [p for p in roots if not patterns or any(fnmatch.fnmatchcase(p, pattern) for pattern in patterns)]
    edges, issues, metadata, digests = {}, {}, {}, {}
    files, json_raw_hashes, builtins, engine_edges = {}, {}, {}, defaultdict(set)
    start_owners = defaultdict(set)
    values, predicate_receipts = {}, {}
    native_entities = None
    native_trial = None
    native_trial_fallback = None
    static_templates = None
    static_loot = None
    static_processors = None
    static_pools = None
    compiled_pool_sizes = {}
    # Only pool and template traversal depends on the owning structure's
    # selected terminal alias map. Share raw parsing/hash receipts across all contexts.
    contexts, context_ids = [{}], {(): 0}
    contextual_nodes = 0
    pending = {(root, 0): SET for root in roots}
    with zipfile.ZipFile(release.source_path) as archive:
        members = template_entries(archive, source.values())
        while pending:
            # One NBT read per distinct template, even across alias contexts.
            targets = {p for (p, _), kind in pending.items() if kind == TEMPLATE and p not in metadata}
            if targets:
                metadata.update(read_templates(release, archive, source, targets, members))
            batch, pending = pending, {}
            for node, kind in sorted(batch.items()):
                path, context_id = node
                edges[node] = {}
                named_loot_overrides = set()
                try:
                    if kind == TEMPLATE:
                        value = metadata[path]
                        if "review" in value:
                            raise ValueError(value["review"][0])
                        digests[path] = release.hashes["other", source[path]]
                        for field, label in (("spawner_entity", "ordinary spawner"),
                                             ("trial_spawner_entity", "trial spawner")):
                            if spawner_types := value.get(field):
                                if native_entities is None:
                                    native_entities, registry_hash = native_entity_registry()
                                for name in spawner_types:
                                    namespace, entity = key(name).split(":")
                                    if namespace != "minecraft" or entity not in native_entities:
                                        raise ValueError(f"{label} physical entity not in pinned engine registry: {name}")
                                builtins[NATIVE_ENTITY_REGISTRY] = registry_hash
                                engine_edges[node].add(NATIVE_ENTITY_REGISTRY)
                        for field in ("trial_full_config", "trial_normal_config", "trial_ominous_config"):
                            for name in value.get(field, ()):
                                if native_trial is None:
                                    native_trial = native_trial_registry_details()
                                full, modes, mode_loot, trial_hash = native_trial
                                targets, selected = trial_named_targets(field, name, full, modes)
                                for target_name in targets:
                                    target = resource("trial_spawner", "minecraft:" + target_name)
                                    if target in data or release_defines(target):
                                        raise ValueError(f"trial spawner config override needs native registry support: {target}")
                                for mode, ominous in selected:
                                    common, items = mode_loot[modes[mode]]
                                    if ominous and items is None:
                                        if native_trial_fallback is None:
                                            native_trial_fallback = native_trial_default_item_loot()
                                        items, fallback_hash = native_trial_fallback
                                        builtins[NATIVE_TRIAL_DEFAULT_LOOT] = fallback_hash
                                        engine_edges[node].add(NATIVE_TRIAL_DEFAULT_LOOT)
                                    candidates = common | {items} if ominous else common
                                    for loot_name in candidates:
                                        target = resource(LOOT, loot_name)
                                        # Native defaults remain opaque engine
                                        # behavior. Only a present source/local
                                        # override creates a staged edge here.
                                        if target in data or release_defines(target):
                                            named_loot_overrides.add(loot_name)
                                builtins[NATIVE_TRIAL_REGISTRY] = trial_hash
                                engine_edges[node].add(NATIVE_TRIAL_REGISTRY)
                        if named_loot_overrides:
                            value["trial_named_loot_overrides"] = sorted(named_loot_overrides)
                    elif path in values:
                        value = values[path]
                    else:
                        if local is None and path in release.issues:
                            raise ValueError(release.issues[path])
                        if path not in data:
                            raise ValueError("missing definition")
                        if local is not None:
                            raw = safe_path(local[path]).read_bytes()
                            value, digest = decode(raw, path)
                        else:
                            value, raw = release.data[path]
                            digest = release.hashes["data", path]
                        structure_json_size(path, raw)
                        values[path] = value
                        files[path] = raw
                        json_raw_hashes[path] = hashlib.sha256(raw).hexdigest()
                        digests[path] = digest
                    receipt = None
                    if kind in (LOOT, PREDICATE):
                        receipt = predicate_receipts.setdefault(path, {"local": -1, "references": {}})
                    selections = pool_alias_contexts(value) if kind == STRUCTURE else (None,)
                    for aliases in selections:
                        if aliases is not None:
                            if aliases not in context_ids:
                                context_ids[aliases] = len(contexts)
                                contexts.append(dict(aliases))
                            context_id = context_ids[aliases]
                        for index, (child, name) in enumerate(chain(children(
                                kind, value, known_optional=known_optional, aliases=aliases,
                                predicate_receipt=receipt),
                                ((LOOT, loot_name) for loot_name in sorted(named_loot_overrides)))):
                            if child == POOL and context_id:
                                name = key(name)
                                name = contexts[context_id].get(name, name)
                            target = resource(child, name)
                            # children(STRUCTURE) yields its start pool first;
                            # all other pool references may be valid fallbacks.
                            if kind == STRUCTURE and index == 0:
                                if (key(name) == "minecraft:empty" and target not in data
                                        and not release_defines(target)):
                                    raise ValueError("empty start pool minecraft:empty")
                                start_owners[target, context_id].add(node)
                            if (target.startswith("minecraft/") and target not in data
                                    and target not in source and not release_defines(target)):
                                if child in (POOL, PROCESSOR) and key(name) == "minecraft:empty":
                                    continue
                                if target not in builtins:
                                    asset = VANILLA / target
                                    if asset.is_file():
                                        builtins[target] = hashlib.sha256(asset.read_bytes()).hexdigest()
                                    elif child == TEMPLATE:
                                        # --port binds local JSON to verified
                                        # release NBT. A local-only template
                                        # does not authorize replacing it with
                                        # a different compiled engine leaf.
                                        if port:
                                            directory = Path(port) / "resources/data"
                                            legacy = target.replace("/structure/", "/structures/", 1)
                                            if any(safe_path(directory / candidate).exists()
                                                   for candidate in (target, legacy)):
                                                raise ValueError(f"local template absent from verified release {target}")
                                        if static_templates is None:
                                            static_templates = native_template_registry()
                                        builtins[target] = engine_template_digest(target, static_templates)
                                    elif child in (BIOME, BIOME_TAG):
                                        digest = static_biome_digest(target)
                                        if digest is None:
                                            raise ValueError(f"unavailable engine resource {target}")
                                        builtins[target] = digest
                                    elif child in (LOOT, PREDICATE):
                                        if static_loot is None:
                                            static_loot = native_loot_registry()
                                        builtins[target] = engine_loot_digest(target, static_loot)
                                    elif child == PROCESSOR:
                                        if static_processors is None:
                                            static_processors = native_processor_registry()
                                        builtins[target] = engine_processor_digest(target, static_processors)
                                    elif child == POOL:
                                        if static_pools is None:
                                            static_pools = native_pool_registry()
                                        builtins[target] = engine_pool_digest(target, static_pools)
                                        compiled_pool_sizes[target] = static_pools[0][native_pool_path(target)]
                                    else:
                                        raise ValueError(f"unavailable engine resource {target}")
                                engine_edges[node].add(target)
                                continue
                            if (child == BIOME_TAG and target.startswith("c/")
                                    and target not in data and not release_defines(target)
                                    and (digest := static_biome_digest(target)) is not None):
                                # Generated conventional tags are real native
                                # members even without raw Minecraft assets.
                                builtins[target] = digest
                                engine_edges[node].add(target)
                                continue
                            target_context = context_id if child in (POOL, TEMPLATE) else 0
                            target_node = (target, target_context)
                            if target_node not in edges and target_node not in batch and target_node not in pending:
                                if target_context:
                                    if contextual_nodes >= MAX_ALIAS_CONTEXT_NODES:
                                        raise ValueError("pool alias closure exceeds context limit")
                                    contextual_nodes += 1
                                pending[target_node] = child
                            edges[node][target_node] = child
                except (ValueError, RecursionError) as error:
                    issues[node] = str(error)
    # Local raw start pools cannot be empty: the native start selection
    # indexes its first element when the total is zero. Keep this issue on
    # the owning structure, not a shared pool that another root uses only
    # as a legal empty fallback. Opaque builtins remain hashed leaves.
    for (pool_path, _), owners in start_owners.items():
        pool = values.get(pool_path)
        if ((isinstance(pool, dict) and pool.get("elements") == [])
                or compiled_pool_sizes.get(pool_path) == 0):
            for owner in owners:
                issues.setdefault(owner, f"empty start pool {pool_path}")
    if package:
        for node in edges:
            path, _ = node
            if path not in digests:
                continue
            kind, name = ("other", "data/" + path) if path.endswith(".nbt") else ("data", path)
            if (kind, name) not in package.hashes:
                issues[node] = "missing from package"
            elif package.hashes[kind, name] != digests[path] or path in package.issues:
                issues[node] = "package differs"

    # SET-only exclusion edges are context-independent. Do not treat a valid
    # jigsaw pool/template cycle, including one in an alias context, as a
    # recursive structure-set placement check.
    plain_edges = {path: {child[0]: kind for child, kind in targets.items()}
                   for (path, context), targets in edges.items()
                   if context == 0 and path.split("/", 1)[1].startswith((SET + "/", PREDICATE + "/"))}
    for path in cyclic_exclusions(plain_edges):
        issues.setdefault((path, 0), "cyclic local structure-set exclusion dependency")
    # Named loot predicates are recursively resolved at runtime. Do not
    # certify a hard local reference cycle (or a root that reaches one).
    for path in cyclic_kind_dependencies(plain_edges, PREDICATE):
        issues.setdefault((path, 0), "cyclic local loot predicate dependency")
    for path in excessive_predicate_depth(predicate_receipts):
        issues.setdefault((path, 0), "cumulative loot predicate nesting exceeds native condition limit")

    graph = []
    for root in roots:
        nodes, stack = set(), [(root, 0)]
        while stack:
            node = stack.pop()
            if node not in nodes:
                nodes.add(node)
                stack.extend(edges[node])
        paths = {path for path, _ in nodes}
        row = dict(root=root, resources=sorted(paths), templates=sorted(paths & metadata.keys()),
                   engine=sorted({target for node in nodes for target in engine_edges.get(node, ())}))
        by_path = defaultdict(set)
        for node in nodes & issues.keys():
            by_path[node[0]].add(issues[node])
        problems = {path: "; ".join(sorted(messages)) for path, messages in sorted(by_path.items())}
        if not row["templates"] and not problems:
            problems[root] = "no local templates"
        if problems:
            row["review"] = problems
        graph.append(row)
    report = dict(sha256=release.sha256, definitions="port" if port else "archive",
                  sets=graph, templates=metadata, hashes=digests,
                  json_raw_hashes=json_raw_hashes, engine_resources=builtins)
    if package:
        report["package_sha256"] = package.sha256
    return report, files


def resolved_paths(release, report):
    """The selected graph's local paths must match its data and template receipts."""
    if (not isinstance(report, dict) or report.get("sha256") != release.sha256
            or report.get("definitions") not in ("archive", "port")
            or not isinstance(report.get("sets"), list) or not report["sets"]
            or not isinstance(report.get("hashes"), dict) or not isinstance(report.get("templates"), dict)
            or not isinstance(report.get("engine_resources"), dict)):
        raise ValueError("select resolved structure sets before staging")
    paths, engines, roots = set(), set(), set()
    for row in report["sets"]:
        if not isinstance(row, dict) or "review" in row:
            raise ValueError("select resolved structure sets before staging")
        root = row.get("root")
        resources, template_paths, engine_paths = row.get("resources"), row.get("templates"), row.get("engine")
        if (not isinstance(root, str) or root in roots or not isinstance(resources, list)
                or not isinstance(template_paths, list) or not isinstance(engine_paths, list)
                or any(not isinstance(path, str) or canonical(path) != path
                       or not path.endswith((".json", ".nbt")) for path in resources + engine_paths)
                or any(not isinstance(path, str) for path in template_paths)):
            raise ValueError("invalid selected structure closure")
        members = set(resources)
        if (len(members) != len(resources) or root not in members or not root.endswith(".json")
                or len(set(template_paths)) != len(template_paths)
                or set(template_paths) != {path for path in members if path.endswith(".nbt")}):
            raise ValueError("invalid selected structure closure")
        if len(set(engine_paths)) != len(engine_paths):
            raise ValueError("invalid selected structure engine closure")
        roots.add(root)
        paths.update(members)
        engines.update(engine_paths)
    template_paths = {path for path in paths if path.endswith(".nbt")}
    if set(report["hashes"]) != paths or set(report["templates"]) != template_paths:
        raise ValueError("structure closure does not match dependency receipts")
    if paths & engines or set(report["engine_resources"]) != engines:
        raise ValueError("structure engine closure does not match dependency receipts")
    return paths, template_paths, engines


def verify_engine_receipts(report, engine_paths):
    static_templates = None
    static_loot = None
    static_processors = None
    static_pools = None
    static_biomes = None
    static_biome_tags = None
    for path in sorted(engine_paths):
        if path == NATIVE_ENTITY_REGISTRY:
            try:
                _, digest = native_entity_registry()
            except (OSError, ValueError) as error:
                raise ValueError(f"engine dependency changed before staging {path}") from error
        elif path == NATIVE_TRIAL_REGISTRY:
            try:
                _, _, digest = native_trial_registry()
            except (OSError, ValueError) as error:
                raise ValueError(f"engine dependency changed before staging {path}") from error
        elif path == NATIVE_TRIAL_DEFAULT_LOOT:
            try:
                _, digest = native_trial_default_item_loot()
            except (OSError, ValueError) as error:
                raise ValueError(f"engine dependency changed before staging {path}") from error
        else:
            asset = safe_path(VANILLA / path)
            if path.startswith("minecraft/") and asset.is_file():
                digest = hashlib.sha256(asset.read_bytes()).hexdigest()
            elif path.startswith("minecraft/structure/") and path.endswith(".nbt"):
                try:
                    if static_templates is None:
                        static_templates = native_template_registry()
                    digest = engine_template_digest(path, static_templates)
                except (OSError, ValueError) as error:
                    raise ValueError(f"engine dependency changed before staging {path}") from error
            elif (candidate := native_biome_path(path)) is not None:
                try:
                    kind, name = candidate
                    if static_biomes is None:
                        static_biomes = native_biome_registry()
                    if kind == BIOME_TAG and static_biome_tags is None:
                        static_biome_tags = native_biome_tag_registry(static_biomes)
                    members, digest = static_biomes if kind == BIOME else static_biome_tags
                    if name not in members:
                        raise ValueError("missing pinned engine biome member")
                except (OSError, ValueError) as error:
                    raise ValueError(f"engine dependency changed before staging {path}") from error
            elif native_loot_path(path) is not None:
                try:
                    if static_loot is None:
                        static_loot = native_loot_registry()
                    digest = engine_loot_digest(path, static_loot)
                except (OSError, ValueError) as error:
                    raise ValueError(f"engine dependency changed before staging {path}") from error
            elif native_processor_path(path) is not None:
                try:
                    if static_processors is None:
                        static_processors = native_processor_registry()
                    digest = engine_processor_digest(path, static_processors)
                except (OSError, ValueError) as error:
                    raise ValueError(f"engine dependency changed before staging {path}") from error
            elif native_pool_path(path) is not None:
                try:
                    if static_pools is None:
                        static_pools = native_pool_registry()
                    digest = engine_pool_digest(path, static_pools)
                except (OSError, ValueError) as error:
                    raise ValueError(f"engine dependency changed before staging {path}") from error
            else:
                raise ValueError(f"engine dependency changed before staging {path}")
        if digest != report["engine_resources"][path]:
            raise ValueError(f"engine dependency changed before staging {path}")


def _template_members(release, report, template_paths):
    source = indexed(release)
    with zipfile.ZipFile(release.source_path) as archive:
        members = template_entries(archive, (source[path] for path in template_paths if path in source))
        for path in sorted(template_paths):
            member = members.get(source.get(path))
            if member is None:
                raise ValueError(f"missing selected template {path}")
            if not 0 < member.file_size <= MAX_TEMPLATE:
                raise ValueError(f"oversized structure {path}")
            raw = archive.read(member)
            digest = hashlib.sha256(raw).hexdigest()
            if (digest != report["hashes"][path]
                    or digest != release.hashes["other", source[path]]):
                raise ValueError(f"template changed before staging {path}")
            yield "data/" + path, raw


def templates(release, report):
    _, template_paths, engine_paths = resolved_paths(release, report)
    verify_engine_receipts(report, engine_paths)
    yield from _template_members(release, report, template_paths)


def stage(target, release, report, files):
    """Create a new local ZIP. Never modify a release, native crate or existing archive."""
    if target.suffix != ".zip" or safe_path(target).exists():
        raise ValueError("choose a new local .zip output")
    if (not isinstance(report, dict) or not isinstance(report.get("sets"), list)
            or not report["sets"] or any(not isinstance(row, dict) or "review" in row for row in report["sets"])):
        raise ValueError("unresolved structure sets")
    paths, template_paths, engine_paths = resolved_paths(release, report)
    verify_engine_receipts(report, engine_paths)
    json_paths = paths - template_paths
    raw_hashes = report.get("json_raw_hashes")
    if (not isinstance(files, dict) or not isinstance(raw_hashes, dict)
            or set(raw_hashes) != json_paths):
        raise ValueError("selected structure JSON files do not match dependency receipts")
    # --port intentionally stages only original templates; the local port
    # already owns the selected JSON definitions. A nonempty mapping is
    # an explicit JSON bundle request and must cover the whole closure.
    # Templates-only staging does not reread the port's on-disk JSON.
    templates_only = report["definitions"] == "port" and not files
    if not templates_only and set(files) != json_paths:
        raise ValueError("selected structure JSON files do not match dependency receipts")
    for path, raw in sorted(files.items()):
        # Keep semantic hashes for comparing releases, but bind staging to
        # the exact JSON bytes inspected, including local-port formatting.
        if not isinstance(raw, bytes) or hashlib.sha256(raw).hexdigest() != raw_hashes[path]:
            raise ValueError(f"structure JSON changed before staging {path}")
        structure_json_size(path, raw)
        _, digest = decode(raw, path)
        if digest != report["hashes"][path]:
            raise ValueError(f"structure JSON digest differs {path}")
        if report["definitions"] == "archive":
            source = release.data.get(path)
            if source is None or source[1] != raw:
                raise ValueError(f"structure JSON differs from release {path}")
    target.parent.mkdir(parents=True, exist_ok=True)
    # Build privately on the same filesystem. Publish only a closed ZIP;
    # an existing destination or one created during validation must survive.
    with tempfile.TemporaryDirectory(prefix=".structure-stage-", dir=target.parent) as directory:
        temporary = Path(directory) / "pack.zip"
        with zipfile.ZipFile(temporary, "w", compression=zipfile.ZIP_DEFLATED) as out:
            for path, raw in sorted(files.items()):
                out.writestr("data/" + path, raw)
            for name, raw in _template_members(release, report, template_paths):
                out.writestr(name, raw)
        safe_path(target)
        os.link(temporary, target)


def snapshot(path):
    if safe_path(path).stat().st_size > MAX_BATCH:
        raise ValueError(f"{path}: oversized structure report")
    source, _ = decode(path.read_bytes(), path)
    if (not isinstance(source, dict) or source.get("definitions") not in ("archive", "port")
            or not isinstance(source.get("sha256"), str) or not isinstance(source.get("sets"), list)
            or not all(isinstance(source.get(k), dict) for k in ("hashes", "engine_resources"))):
        raise ValueError(f"{path}: expected a structure report with engine dependencies")
    roots = set()
    for row in source["sets"]:
        if (not isinstance(row, dict) or not isinstance(row.get("root"), str) or row["root"] in roots
                or not all(isinstance(row.get(k), list) and all(isinstance(v, str) for v in row[k])
                           for k in ("resources", "engine"))):
            raise ValueError(f"{path}: invalid structure set")
        roots.add(row["root"])
    return source


def changes(before, after):
    if before["definitions"] != after["definitions"]:
        raise ValueError("compare reports using the same source of JSON definitions")
    old = {row["root"]: row for row in before["sets"]}
    for row in after["sets"]:
        prior = old.pop(row["root"], {})
        for family, index, field in (("resources", "hashes", "changed"),
                                     ("engine", "engine_resources", "engine_changed")):
            left, right = set(prior.get(family, ())), set(row[family])
            row[field] = sorted((left ^ right) | {
                p for p in left & right if before[index].get(p) != after[index].get(p)})
    after["retired"] = sorted(old)
    after["against_sha256"] = before["sha256"]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--port", type=Path, help="use the native port's JSON definitions to select release NBT")
    parser.add_argument("--select", action="append", default=[], help="structure-set path glob below data/")
    base = parser.add_mutually_exclusive_group()
    base.add_argument("--against", type=Path, help="compare the dependency graph with an earlier archive")
    base.add_argument("--against-report", type=Path, help="compare a saved report, including previous engine data")
    parser.add_argument("--report", type=Path, help="save a new UTF-8 JSON report for the next update")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", type=Path, metavar="PACKAGE", help="verify the resources actually shipped in a .mmc")
    mode.add_argument("--stage", type=Path, metavar="ZIP", help="write selected resources to a new local ZIP")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    if args.port and not (args.port / "Cargo.toml").is_file():
        parser.error("expected an existing native port")
    if args.stage and not (args.port or args.select):
        parser.error("use --select or --port to choose the structure sets")
    try:
        release = Release(args.jar, normalize=False)
        package = Release(args.check, normalize=False) if args.check else None
        report, files = inspect(release, port=args.port, patterns=args.select, package=package)
        if args.against or args.against_report:
            prior = (snapshot(args.against_report) if args.against_report else
                     inspect(Release(args.against, normalize=False), port=args.port)[0])
            if args.select:
                prior["sets"] = [row for row in prior["sets"]
                                 if any(fnmatch.fnmatchcase(row["root"], p) for p in args.select)]
            changes(prior, report)
        rejected = [row for row in report["sets"] if "review" in row]
        blocked = not report["sets"] or rejected or report.get("retired")
        if args.report:
            if args.report.suffix != ".json":
                raise ValueError("choose a new .json report")
            with safe_path(args.report).open("x", encoding="utf-8") as out:
                json.dump(report, out, indent=2, sort_keys=True)
                out.write("\n")
        if args.stage and not blocked:
            stage(args.stage, release, report, {} if args.port else files)
        if args.json:
            print(json.dumps(report, indent=2, sort_keys=True))
        else:
            print(f"{len(report['sets'])} sets, {len(report['templates'])} templates, {len(rejected)} need review.")
            for row in report["sets"]:
                print(f"{row['root']} {len(row['templates'])} templates", end="")
                if "changed" in row:
                    print(f", {len(row['changed'])} local and {len(row['engine_changed'])} engine changes", end="")
                print()
                for path, issue in row.get("review", {}).items():
                    print(f"  {path}  {issue}")
            for retired in report.get("retired", ()):
                print(f"Retired {retired}")
        return 1 if (args.stage or args.check) and blocked else 0
    except (OSError, ValueError, zipfile.BadZipFile) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    sys.exit(main())
