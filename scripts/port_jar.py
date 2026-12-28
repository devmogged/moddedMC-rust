#!/usr/bin/env python3
"""Compare Java releases and import reviewed data into a drop-in Rust port."""

import argparse
import fnmatch
import hashlib
import json
import os
import pickle
import re
import stat
import sys
import tempfile
import threading
import zipfile
import zlib
from collections import Counter, OrderedDict
from contextlib import contextmanager
from contextvars import ContextVar
from copy import deepcopy
from pathlib import Path
from typing import NamedTuple

import port_board
import port_bottling
import port_classfile
import port_data_maps
from port_crafting import CRAFT_MENUS
import port_mechanical
from port_basin import BASIN_TYPES, convert_fluid, normalize as normalize_basin, thermal_sources
from port_cooking import STATIONS, station
from port_depot import TYPES as DEPOT_TYPES, normalize as normalize_depot, normalize_assembly
from port_processing import FAN_TYPES, GRIND_TYPES, normalize as normalize_processing

# Read entries in memory, never run loader code or extract a ZIP tree.
MAX_ENTRIES = 100_000
MAX_MEMBER = 32 << 20
MAX_TOTAL = 512 << 20
MAX_RESOURCE_INDEX_BYTES = 16 << 20
MAX_RESOURCE_INDEX_GROUPS = 4096
RESOURCE_INDEX_KINDS = frozenset({"recipe", "advancement", "tags", "curios"})
LEGACY = {"recipes": "recipe", "loot_tables": "loot_table", "advancements": "advancement"}
TAG_LEGACY = {"blocks": "block", "items": "item", "entity_types": "entity_type",
              "fluids": "fluid", "game_events": "game_event"}
VANILLA_RECIPES = {
    "minecraft:" + kind for kind in (
        "crafting_shaped", "crafting_shapeless", "stonecutting", "smithing_transform", "smithing_trim"
    )
} | set(STATIONS)
CONDITIONS = {"conditions", "neoforge:conditions", "forge:conditions", "fabric:load_conditions"}
LOAD_CONDITION_KEY = re.compile(r"[a-z0-9_.-]+:load_conditions")
RESERVED = re.compile(r"(?:con|prn|aux|nul|com\d|lpt\d)(?:\..*)?")


def condition_fields(value):
    """Keep opaque loader-extension keys visible without interpreting their values."""
    return (value.keys() & CONDITIONS) | {
        key for key in value if isinstance(key, str) and LOAD_CONDITION_KEY.fullmatch(key)
    }


def opaque_condition_reason(value):
    fields = condition_fields(value) - CONDITIONS
    return f"unsupported loader condition field: {min(fields)}" if fields else None


def identifier(part):
    return (re.fullmatch(r"[a-z0-9_.-]+", part) and not part.endswith(".")
            and not RESERVED.fullmatch(part))


def canonical(name):
    """Use one key for a resource across singular/plural folder migrations."""
    parts = name.split("/")
    if len(parts) < 3 or not all(map(identifier, parts)) or parts[-1] == ".json":
        raise ValueError(f"invalid data path {name!r}")
    parts[1] = LEGACY.get(parts[1], parts[1])
    if parts[1] == "tags" and len(parts) >= 4:
        parts[2] = TAG_LEGACY.get(parts[2], parts[2])
    return "/".join(parts)


def unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate key {key!r}")
        result[key] = value
    return result


def decode(raw, path, pairs=unique):
    try:
        value = json.loads(raw.decode("utf-8-sig"), object_pairs_hook=pairs)
        # Keep booleans distinct from integers and reject NaN/Infinity.
        normalized = json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)
        # A tag and a direct ID may apply to the same member. The later entry wins.
        if "/data_maps/" in str(path) and isinstance(value, dict) and isinstance(value.get("values"), dict):
            normalized += json.dumps(list(value["values"]))
        return value, hashlib.sha256(normalized.encode()).hexdigest()
    except (ValueError, RecursionError) as error:
        raise ValueError(f"{path}: {error}") from error


def native_manifest(path):
    """Read the identity of a local .mmc without unpacking a library."""
    with zipfile.ZipFile(path) as archive:
        entries = [e for e in archive.infolist() if e.filename == "mod.json"]
        if not entries:
            raise ValueError(f"missing mod.json in {path}")
        if len(entries) != 1 or entries[0].file_size > MAX_MEMBER:
            raise ValueError(f"duplicate or oversized mod.json in {path}")
        metadata, _ = decode(archive.read(entries[0]), path)
    if not isinstance(metadata, dict) or metadata.get("id") != path.stem:
        raise ValueError(f"{path} must be named after its package ID")
    return metadata


AMBIGUOUS = object()


def language_bytes(raw, path):
    """Restore two missing separators in the exact Alex's Mobs 1.22.9 Swedish resource."""
    if (path == "assets/alexsmobs/lang/sv_se.json"
            and hashlib.sha256(raw).hexdigest() == "706372b8f0c321d5eba1493b5065cdd709627b2adb807f298ee39221a9b2a932"):
        return raw[:73889] + b"," + raw[73889:75727] + b"," + raw[75727:]
    return raw


def lang(raw, path):
    """Decode a language file whose comment keys often repeat.

    Minecraft keeps the last value of a repeated key. A repeat with different text maps to
    AMBIGUOUS instead, so no label is chosen by its position in the file."""
    repeated = set()

    def pairs(items):
        # Inner objects finish first, so the last call is the top level.
        result = {}
        repeated.clear()
        for key, value in items:
            if key in result and result[key] != value:
                repeated.add(key)
            result[key] = value
        return result

    value, _ = decode(language_bytes(raw, path), path, pairs)
    if not isinstance(value, dict):
        return {}
    return value | dict.fromkeys(repeated, AMBIGUOUS)


# Registry changes in 1.20.3 and 1.21.9. Tag names and recipe IDs are separate.
REGISTRY_RENAMES = {"minecraft:grass": "minecraft:short_grass", "minecraft:chain": "minecraft:iron_chain"}


def target_tag(value):
    if not isinstance(value, dict) or not isinstance(value.get("values"), list):
        return value

    def rename(entry):
        if isinstance(entry, str):
            return REGISTRY_RENAMES.get(entry if ":" in entry else "minecraft:" + entry, entry)
        if isinstance(entry, dict) and entry.keys() <= {"id", "required"} and isinstance(entry.get("id"), str):
            return dict(entry, id=rename(entry["id"]))
        return entry

    return dict(value, values=[rename(entry) for entry in value["values"]])


def target_recipe(value, basin_bucket=None, *, inline_bucket=1000):
    def convert(ingredient):
        if isinstance(ingredient, str):
            tag = ingredient.startswith("#")
            name = ingredient.removeprefix("#")
            if ":" not in name and name:
                name = "minecraft:" + name
            return "#" + name if tag else REGISTRY_RENAMES.get(name, name)
        if isinstance(ingredient, list):
            return [convert(v) for v in ingredient]
        if isinstance(ingredient, dict) and ingredient.keys() == {"item"}:
            return {"item": convert(ingredient["item"])}
        if isinstance(ingredient, dict) and ingredient.keys() == {"tag"}:
            tag = ingredient["tag"]
            if isinstance(tag, str) and tag and ":" not in tag:
                return {"tag": "minecraft:" + tag}
        return ingredient

    if not isinstance(value, dict) or opaque_condition_reason(value):
        return value
    kind = value.get("type")
    if isinstance(kind, str) and "minecraft:" + kind in VANILLA_RECIPES:
        kind = "minecraft:" + kind
        value = dict(value, type=kind)
    if isinstance(kind, str) and kind in VANILLA_RECIPES:
        # Output IDs changed with the registry too. Other fields may just be text with the same spelling.
        result = value.get("result")
        if isinstance(result, dict):
            result = {key: convert(v) if key in {"item", "id"} and isinstance(v, str) else v
                      for key, v in result.items()}
        elif isinstance(result, str):
            result = convert(result)
        if "result" in value:
            value = dict(value, result=result)
        if kind == "minecraft:smithing_transform":
            value = {key: convert(v) if key in {"template", "base", "addition"} else v
                     for key, v in value.items()}
    if kind == "create:sequenced_assembly":
        return normalize_assembly(value, inline_bucket, CONDITIONS)
    if kind == "createaddition:liquid_burning":
        # The native burner selects by serializer, not path. Preserve loader
        # conditions for reload; the virtual bucket is not the amount debited.
        inputs = value.get("ingredients")
        if not isinstance(inputs, list) or len(inputs) != 1:
            raise ValueError("expected one sized fluid input")
        return dict(value, ingredients=[convert_fluid(inputs[0], bucket=inline_bucket)])
    if isinstance(kind, str) and kind in BASIN_TYPES and not value.keys() & CONDITIONS:
        return normalize_basin(value, basin_bucket, inline_bucket=inline_bucket)
    if isinstance(kind, str) and kind in port_bottling.TYPES and not value.keys() & CONDITIONS:
        return port_bottling.normalize(value, inline_bucket)
    if kind == port_mechanical.TYPE and not value.keys() & CONDITIONS:
        return port_mechanical.normalize(value)
    if kind == port_board.TYPE and not value.keys() & CONDITIONS:
        return port_board.normalize(value)
    if isinstance(kind, str) and kind in DEPOT_TYPES and not value.keys() & CONDITIONS:
        return normalize_depot(value)
    if isinstance(kind, str) and kind in GRIND_TYPES | FAN_TYPES and not value.keys() & CONDITIONS:
        return normalize_processing(value)
    if kind == "minecraft:crafting_shaped" and isinstance(value.get("key"), dict):
        return dict(value, key={k: convert(v) for k, v in value["key"].items()})
    if kind == "minecraft:crafting_shapeless" and "ingredients" in value:
        return dict(value, ingredients=convert(value["ingredients"]))
    if (isinstance(kind, str) and (kind in STATIONS or kind == "minecraft:stonecutting")
            and "ingredient" in value):
        result = value.get("result")
        if isinstance(result, str):
            result = {"id": result}
        if not isinstance(result, dict):
            return value
        target = dict(value, ingredient=convert(value["ingredient"]), result=result)
        if kind == "minecraft:stonecutting" and "count" in value:
            if "count" in result and (
                    type(result["count"]) is not int or type(value["count"]) is not int
                    or result["count"] != value["count"]):
                return value
            target["result"] = dict(result, count=target.pop("count"))
        return target
    return value


def target_loot(value):
    """Adapt released legacy enchantment selections without changing modern loot."""
    def modifier(function):
        if (not isinstance(function, dict)
                or function.get("type", function.get("function"))
                not in ("minecraft:enchant_randomly", "enchant_randomly")
                or "enchantments" not in function):
            return function
        choices = function["enchantments"]
        if (function.keys() - {"function", "type", "conditions", "enchantments"}
                or not isinstance(choices, list) or len(choices) > 256
                or not all(isinstance(id, str) and len(id) <= 256
                           and re.fullmatch(r"(?:[a-z0-9_.-]+:)?[a-z0-9_.-]+(?:/[a-z0-9_.-]+)*", id)
                           for id in choices)):
            raise ValueError("review legacy random enchantment selection")
        result = {key: member for key, member in function.items() if key != "enchantments"}
        if choices:
            # The old nonempty list is authored directly. It skips the
            # compatibility selection used by the old empty/all variant.
            result.update(options=choices, only_compatible=False)
        return result

    def walk(node, depth=0):
        if not isinstance(node, dict):
            return node
        if depth > 64:
            raise ValueError("review oversized loot-table nesting")
        result = dict(node)
        for group in ("functions", "modifier"):
            if group in node:
                value = node[group]
                result[group] = list(map(modifier, value)) if isinstance(value, list) else modifier(value)
        for group in ("pools", "entries", "children"):
            if isinstance(node.get(group), list):
                result[group] = [walk(child, depth + 1) for child in node[group]]
        if node.get("type") in ("minecraft:loot_table", "loot_table") and isinstance(node.get("value"), dict):
            result["value"] = walk(node["value"], depth + 1)
        return result

    return walk(value)


def category(name):
    if name.startswith("data/") and name.endswith(".json"):
        return "data"
    if name.endswith(".class"):
        return "class"
    if name.endswith(".jar"):
        return "nested"
    if name.endswith(".json") and "mixin" in name.lower():
        return "mixin"
    if name.startswith("assets/"):
        return "assets"
    return "other"


# Reuse only within one synchronous production plan/refresh, never process-wide
# by path. This bound covers ordered raw data rows and retained decoded metadata;
# class, asset, nested archive and mixin payloads are never retained.
_RELEASE_REUSE = ContextVar("release_metadata_reuse", default=None)
_MEMBER_RECEIPT_REUSE = ContextVar("member_receipt_reuse", default=None)
MAX_MEMBER_RECEIPT_ENTRIES = 32
_RELEASE_CACHE_LOCK = threading.Lock()


class _MultiVisitor:
    """Fan out one verified archive pass across multiple visitors without retaining bytes."""

    __slots__ = ("visitors", "selectors")

    def __init__(self, visitors):
        self.visitors = tuple(visitors)
        self.selectors = tuple(type(v).__dict__.get("wants_release_member") for v in self.visitors)

    def wants_release_member(self, kind, name):
        return any(sel is None or sel(v, kind, name) for v, sel in zip(self.visitors, self.selectors))

    def __call__(self, kind, name, raw):
        for v, sel in zip(self.visitors, self.selectors):
            if sel is None or sel(v, kind, name):
                v(kind, name, raw)
MAX_REUSE_ESTIMATE = 128 << 20
# A full plan spans multiple complete pack-wide passes. Retain more cheap
# verified raw archives under the same aggregate byte budget, but keep the
# expensive caller-decoded variant tier small.
MAX_RAW_REUSE_ENTRIES = 32
MAX_VARIANT_REUSE_ENTRIES = 4


@contextmanager
def reuse_release_metadata():
    """Share exact content-addressed metadata during one generation batch."""
    if _RELEASE_REUSE.get() is not None:
        yield
        return
    token = _RELEASE_REUSE.set(OrderedDict())
    member_token = _MEMBER_RECEIPT_REUSE.set(OrderedDict())
    try:
        yield
    finally:
        _MEMBER_RECEIPT_REUSE.reset(member_token)
        _RELEASE_REUSE.reset(token)


def _release_stamp(source):
    info = os.fstat(source.fileno())
    return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns


_DISK_CACHE_SCHEMA = 1
_DISK_CACHE_MAX_BYTES = 64 << 20
_DISK_CACHE_TRIM_BYTES = 48 << 20
_DISK_CACHE_MAX_FILES = 128
_DISK_CACHE_MAX_ENTRY_BYTES = 8 << 20
# A cache is optional. Bound its decoded document independently of compression;
# larger released metadata still uses the existing cold admission path.
_DISK_CACHE_MAX_PAYLOAD_BYTES = 128 << 20
_DISK_CACHE_MIN_JAR_BYTES = 64 << 10


def _jar_disk_cache_root(jar_size=None):
    if os.environ.get("MMC_PORT_NO_JAR_CACHE", "").strip().lower() in {"1", "true", "yes"}:
        return None
    override = os.environ.get("MMC_PORT_JAR_CACHE_DIR", "").strip()
    if override:
        return Path(override)
    if jar_size is not None and jar_size < _DISK_CACHE_MIN_JAR_BYTES:
        return None
    return Path(__file__).resolve().parent.parent / "cache" / "port-jar-index"


def _jar_disk_cache_path(root, key):
    sha256, basin_bucket, normalize, inventory_progression = key
    digest = hashlib.sha256(
        (f"v{_DISK_CACHE_SCHEMA}\0{sha256}\0{basin_bucket}\0{int(normalize)}\0{int(inventory_progression)}"
         f"\0{MAX_ENTRIES}\0{MAX_MEMBER}\0{MAX_TOTAL}").encode("utf-8")
    ).hexdigest()[:32]
    return root / f"{digest}.json.z"


def _prune_jar_disk_cache(root):
    try:
        entries = []
        total = 0
        with os.scandir(root) as it:
            for entry in it:
                if not entry.name.endswith(".json.z") or not entry.is_file(follow_symlinks=False):
                    continue
                st = entry.stat(follow_symlinks=False)
                total += st.st_size
                entries.append((st.st_mtime_ns, st.st_size, entry.path))
        if len(entries) <= _DISK_CACHE_MAX_FILES and total <= _DISK_CACHE_MAX_BYTES:
            return
        entries.sort()
        target_files = max(1, (_DISK_CACHE_MAX_FILES * 3) // 4)
        remaining = len(entries)
        for _, size, path in entries:
            if remaining <= target_files and total <= _DISK_CACHE_TRIM_BYTES:
                break
            try:
                os.unlink(path)
                total -= size
                remaining -= 1
            except OSError:
                pass
    except OSError:
        pass


def _disk_cache_entry(root, key):
    """An optional cache may only use a regular leaf in a direct root."""
    safe_path(root, directory=True)
    if root.exists() and os.name == "nt" and (
            root.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT):
        raise ValueError("linked or indirect cache root")
    path = _jar_disk_cache_path(root, key)
    try:
        info = path.lstat()
    except FileNotFoundError:
        return path, None
    if not stat.S_ISREG(info.st_mode) or (os.name == "nt" and
            info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT):
        raise ValueError("not a regular disk cache entry")
    return path, info


def _load_jar_disk_cache(key, release, jar_size):
    root = _jar_disk_cache_root(jar_size)
    if root is None:
        return False
    try:
        cache_path, info = _disk_cache_entry(root, key)
        if info is None or not 0 < info.st_size <= _DISK_CACHE_MAX_ENTRY_BYTES:
            return False
        with cache_path.open("rb") as stream:
            raw_blob = stream.read(_DISK_CACHE_MAX_ENTRY_BYTES + 1)
        if not 0 < len(raw_blob) <= _DISK_CACHE_MAX_ENTRY_BYTES:
            return False
        inflater = zlib.decompressobj()
        payload = inflater.decompress(raw_blob, _DISK_CACHE_MAX_PAYLOAD_BYTES + 1)
        if (len(payload) > _DISK_CACHE_MAX_PAYLOAD_BYTES or not inflater.eof
                or inflater.unused_data or inflater.unconsumed_tail):
            return False
        obj = json.loads(payload.decode("utf-8"))
    except (OSError, zlib.error, ValueError, RuntimeError, MemoryError):
        return False
    if (not isinstance(obj, dict)
            or obj.get("schema") != _DISK_CACHE_SCHEMA
            or obj.get("sha256") != key[0]
            or obj.get("basin_bucket") != key[1]
            or obj.get("normalize") is not key[2]
            or obj.get("inventory_progression") is not key[3]
            or obj.get("limits") != [MAX_ENTRIES, MAX_MEMBER, MAX_TOTAL]):
        return False
    try:
        inline_bucket = obj["inline_bucket"]
        issues = dict(obj["issues"])
        converted = dict(obj["converted"])
        hashes_raw = obj["hashes"]
        data_raw = obj["data"]
        if not isinstance(hashes_raw, list) or len(hashes_raw) > MAX_ENTRIES:
            return False
        hashes = {}
        class_paths, manifests = [], []
        # The original ZIP pass records these two ordered inventories from
        # the same hash keys. A redundant cached index must not hide a class
        # (including a versioned shadow) or advertise a different manifest.
        for row in hashes_raw:
            if (not isinstance(row, list) or len(row) != 3
                    or not all(isinstance(value, str) for value in row)):
                return False
            kind, path, digest = row
            if (kind, path) in hashes:
                return False
            hashes[kind, path] = digest
            if kind == "class":
                class_paths.append(path)
            elif kind == "other" and path.upper() == port_classfile.MANIFEST_PATH:
                manifests.append(path)
        if obj["class_paths"] != class_paths or obj["manifests"] != manifests:
            return False
        if not isinstance(data_raw, list) or len(data_raw) > MAX_ENTRIES:
            return False
        data = ResourceRows()
        for row in data_raw:
            if not isinstance(row, list) or len(row) != 3:
                return False
            path, value, raw_text = row
            if not isinstance(path, str) or not isinstance(raw_text, str) or path in data:
                return False
            data[path] = (value, raw_text.encode("utf-8"))
    except (KeyError, TypeError, ValueError, UnicodeEncodeError, MemoryError):
        return False
    try:
        hashes = port_classfile.IndexedReleaseHashes(
            hashes, index=port_classfile.index_class_members(class_paths, manifests))
    except MemoryError:
        pass
    release.inline_bucket = inline_bucket
    release.data = data
    release.issues = issues
    release.converted = converted
    release.hashes = hashes
    try:
        os.utime(cache_path, None)
    except OSError:
        pass
    return True


def _save_jar_disk_cache(key, release, class_paths, manifests, jar_size):
    root = _jar_disk_cache_root(jar_size)
    if root is None:
        return
    try:
        cache_path, _ = _disk_cache_entry(root, key)
        data_rows = []
        for k, (val, raw) in release.data.items():
            text = raw.decode("utf-8")
            if text.encode("utf-8") != raw:
                return
            data_rows.append([k, val, text])
        payload = {
            "schema": _DISK_CACHE_SCHEMA,
            "sha256": key[0],
            "basin_bucket": key[1],
            "normalize": key[2],
            "inventory_progression": key[3],
            "limits": [MAX_ENTRIES, MAX_MEMBER, MAX_TOTAL],
            "inline_bucket": release.inline_bucket,
            "issues": release.issues,
            "converted": release.converted,
            "hashes": [[k[0], k[1], v] for k, v in release.hashes.items()],
            "data": data_rows,
            "class_paths": class_paths,
            "manifests": manifests,
        }
        encoded = json.dumps(payload, separators=(",", ":"), allow_nan=False).encode("utf-8")
        if len(encoded) > _DISK_CACHE_MAX_PAYLOAD_BYTES:
            return
        blob = zlib.compress(encoded, level=1)
        del encoded
        if len(blob) > _DISK_CACHE_MAX_ENTRY_BYTES:
            return
        root.mkdir(parents=True, exist_ok=True)
        fd, tmp_name = tempfile.mkstemp(prefix=".tmp-jar-", suffix=".json.z", dir=root)
        try:
            with os.fdopen(fd, "wb") as f:
                f.write(blob)
            os.replace(tmp_name, cache_path)
            tmp_name = None
        finally:
            if tmp_name is not None:
                try:
                    os.unlink(tmp_name)
                except OSError:
                    pass
        _prune_jar_disk_cache(root)
    except (OSError, ValueError, TypeError, RuntimeError, MemoryError):
        pass


def _replay_release_visit(source, release, visit):
    """The visitor still receives actual, individually verified class/asset bytes."""
    source.seek(0)
    selector = type(visit).__dict__.get("wants_release_member")
    with zipfile.ZipFile(source) as jar:
        for entry in jar.infolist():
            if entry.is_dir():
                continue
            name = entry.orig_filename
            kind = category(name)
            if kind not in {"class", "assets", "mixin"}:
                continue
            # Only concrete reviewed visitors declare a path-only filter.
            # Unknown callables and subclasses with their own __call__ retain
            # the full original visit. The complete source SHA was verified
            # before this replay; selected members still get independent hashes.
            if selector is not None and not selector(visit, kind, name):
                continue
            raw = jar.read(entry)
            if hashlib.sha256(raw).hexdigest() != release.hashes.get((kind, name)):
                raise ValueError("release member changed during cached analysis")
            visit(kind, name, raw)


def _retain_release_entry(cache, key, entry):
    """Prefer keeping whole-archive evidence over optional normalized clones."""
    raw_tier = len(key) <= 2
    weight = entry[0]
    if weight > MAX_REUSE_ESTIMATE:
        return
    cache.pop(key, None)
    tier = [old for old in cache if (len(old) <= 2) == raw_tier]
    count_limit = MAX_RAW_REUSE_ENTRIES if raw_tier else MAX_VARIANT_REUSE_ENTRIES
    if len(tier) >= count_limit:
        cache.pop(tier[0])
    while cache and sum(item[0] for item in cache.values()) + weight > MAX_REUSE_ESTIMATE:
        if (variant := next((old for old in cache if len(old) > 2), None)) is not None:
            cache.pop(variant)
        elif raw_tier:
            cache.popitem(last=False)
        else:
            # A normalized snapshot can be regenerated from the raw tier
            # without inflating the archive again. Do not evict that evidence.
            return
    cache[key] = entry


def _remember_member_receipt(cache, sha256, hashes):
    weight = (sum(256 + 2 * len(path) for _, path in hashes)
              + port_classfile.retained_class_index_bytes(hashes))
    if weight > MAX_REUSE_ESTIMATE:
        return
    mcache = _MEMBER_RECEIPT_REUSE.get()
    if mcache is not None:
        mcache.pop(sha256, None)
        mcache[sha256] = hashes.copy()
        while len(mcache) > MAX_MEMBER_RECEIPT_ENTRIES:
            mcache.popitem(last=False)


def _remember_raw_release(cache, key, release, fabric, rows, row_weight):
    weight = (row_weight + sum(256 + 2 * len(path) for _, path in release.hashes)
              + port_classfile.retained_class_index_bytes(release.hashes))
    if weight > MAX_REUSE_ESTIMATE:
        return
    try:
        entry = (weight, fabric, tuple(rows), release.hashes.copy())
    except MemoryError:
        return
    _retain_release_entry(cache, key, entry)


def _remember_release(cache, key, release):
    # Account conservatively for decoded JSON containers and per-entry
    # Python metadata. Raw data rows are accounted for separately.
    weight = (sum(8 * len(raw) + 256 for _, raw in release.data.values())
              + sum(256 + 2 * len(path) for _, path in release.hashes)
              + port_classfile.retained_class_index_bytes(release.hashes))
    if weight > MAX_REUSE_ESTIMATE:
        return
    try:
        data = pickle.dumps(dict(release.data), protocol=pickle.HIGHEST_PROTOCOL)
        entry = (weight, release.inline_bucket, data,
                 release.issues.copy(), release.converted.copy(), release.hashes.copy())
    except (RecursionError, MemoryError, pickle.PicklingError):
        # A valid source that is expensive to clone is not an invalid release.
        cache.clear()
        return
    _retain_release_entry(cache, key, entry)


def _restore_raw_release(cache, key, release, normalize, inventory_progression):
    if key not in cache:
        return False
    cache.move_to_end(key)
    _, fabric, rows, hashes = cache[key]
    release.inline_bucket = release.basin_bucket if fabric else 1000
    # Preserve ordered plural/singular collisions, broken JSON and per-option
    # issue/converted precedence. Do not replay only the last canonical value.
    for name, raw, digest, issue in rows:
        # The raw row is the immutable, digest-verified original whose JSON
        # semantics were accepted on the cold pass. Decode a fresh caller-
        # owned mutable value without sorting/serializing/hashing it again.
        # Invalid original rows retain their exact diagnostic and raw digest.
        try:
            value = json.loads(raw.decode("utf-8-sig")) if issue is None else None
        except (ValueError, RecursionError):
            # If this interpreter's decode limit changed since validation,
            # discard the optional replay and return to the complete cold scan.
            cache.pop(key)
            release.data.clear()
            release.hashes.clear()
            release.issues.clear()
            release.converted.clear()
            return False
        release._accept_data(name, raw, value, digest, issue, normalize, inventory_progression)
    if release.hashes != {k: v for k, v in hashes.items() if k[0] == "data"}:
        raise ValueError("inconsistent cached release data identity")
    # Preserve the original archive-order hash iteration as well as equality.
    release.hashes = hashes.copy()
    return True


def _restore_release(cache, key, release):
    if key not in cache:
        return False
    cache.move_to_end(key)
    _, inline_bucket, data, issues, converted, hashes = cache[key]
    # Generator callers own their mutable JSON and metadata, not a sibling's.
    try:
        copied = ResourceRows(pickle.loads(data))
    except (RecursionError, MemoryError, pickle.UnpicklingError):
        cache.pop(key)
        return False
    release.inline_bucket = inline_bucket
    release.data = copied
    release.issues = issues.copy()
    release.converted = converted.copy()
    release.hashes = hashes.copy()
    return True


def _release_data_evidence(name, raw):
    """Validate and identify one original data member before any normalization."""
    name = canonical(name[5:])
    try:
        value, digest = decode(raw, name)
    except ValueError as error:
        return name, None, hashlib.sha256(raw).hexdigest(), str(error)
    return name, value, digest, None


def _resource_matches(name, kind, namespace, section):
    # Domain boundaries are canonical path components, not arbitrary
    # substrings. Keep the raw input path/order and the current row value.
    parts = name.split("/", 3)
    return (len(parts) >= 3 and parts[1] == kind
            and (namespace is None or parts[0] == namespace)
            and (section is None or len(parts) == 4 and parts[2] == section))


class ResourceRows(dict):
    """Caller-owned release data with an optional bounded path-only index.

    JSON values stay mutable and are never part of this index. Canonical
    alias replacement does not reorder keys. No cached selection can survive
    a structural mutation or leak into an independently normalized release.
    """

    __slots__ = ("_domains",)

    def __init__(self, values=(), **kwargs):
        super().__init__(values, **kwargs)
        self._domains = None

    def _index(self):
        groups, weight = {}, 0
        try:
            for path in self:
                parts = path.split("/", 3)
                if len(parts) < 3:
                    continue
                namespace, kind = parts[:2]
                if kind not in RESOURCE_INDEX_KINDS:
                    continue
                keys = [(kind, None, None), (kind, namespace, None)]
                if kind == "tags" and len(parts) == 4:
                    keys += [(kind, None, parts[2]), (kind, namespace, parts[2])]
                for key in keys:
                    if key not in groups:
                        weight += 512 + 4 * sum(len(part) for part in key if part is not None)
                        if len(groups) >= MAX_RESOURCE_INDEX_GROUPS:
                            return False
                        groups[key] = []
                    weight += 16  # list/tuple references to existing canonical keys
                    if weight > MAX_RESOURCE_INDEX_BYTES:
                        return False
                    groups[key].append(path)
            return {key: tuple(rows) for key, rows in groups.items()}
        except MemoryError:
            # Optional acceleration may not turn a valid archive into a failure.
            return False

    def keys_in(self, kind, namespace=None, section=None):
        if kind not in RESOURCE_INDEX_KINDS or section is not None and kind != "tags":
            return (path for path in self if _resource_matches(path, kind, namespace, section))
        if self._domains is None:
            self._domains = self._index()
        if self._domains is False:
            return (path for path in self if _resource_matches(path, kind, namespace, section))
        return self._domains.get((kind, namespace, section), ())

    def __deepcopy__(self, memo):
        # Cached Release snapshots own all JSON values independently. They
        # need not retain the optional index or account for its references.
        result = ResourceRows()
        memo[id(self)] = result
        for key, row in self.items():
            dict.__setitem__(result, deepcopy(key, memo), deepcopy(row, memo))
        return result

    def copy(self):
        return ResourceRows(self)

    def __setitem__(self, key, value):
        if key not in self:
            self._domains = None
        super().__setitem__(key, value)

    def __delitem__(self, key):
        self._domains = None
        super().__delitem__(key)

    def clear(self):
        self._domains = None
        super().clear()

    def pop(self, key, *default):
        self._domains = None
        return super().pop(key, *default)

    def popitem(self):
        self._domains = None
        return super().popitem()

    def setdefault(self, key, default=None):
        if key not in self:
            self._domains = None
        return super().setdefault(key, default)

    def update(self, *args, **kwargs):
        self._domains = None
        super().update(*args, **kwargs)

    def __ior__(self, other):
        self._domains = None
        return super().__ior__(other)


def resource_keys(data, kind, *, namespace=None, section=None, ordered=False):
    """Select an actual canonical resource domain; plain fixture maps still work."""
    keys = (data.keys_in(kind, namespace, section) if isinstance(data, ResourceRows)
            else (path for path in data if _resource_matches(path, kind, namespace, section)))
    return sorted(keys) if ordered else keys


def resource_items(data, kind, *, namespace=None, section=None, ordered=False):
    for path in resource_keys(data, kind, namespace=namespace, section=section, ordered=ordered):
        yield path, data[path]


def accessory_resource_keys(data):
    """One exact Curios layout selection, including the Curios namespace's item tags."""
    return (set(resource_keys(data, "curios")) |
            set(resource_keys(data, "tags", namespace="curios", section="item")))


class ReleaseMembers(NamedTuple):
    """Only the source identity and caller-owned, verified member hashes."""

    source_path: Path
    sha256: str
    hashes: dict


def comment_only_entity_alias(path, first, second):
    """An entity folder migration may have added only loader-ignored prose."""
    if path.split("/")[1:3] != ["tags", "entity_type"]:
        return False
    if any(reason(path, value, set()) for value in (first, second)):
        return False
    # reason() has checked the schema, literal IDs and required booleans.
    # Retain ordering, optionality and presence of an explicit replace flag.
    return ({k: v for k, v in first.items() if k != "__comment"}
            == {k: v for k, v in second.items() if k != "__comment"})


class Release:
    @classmethod
    def members(cls, path):
        """Read complete archive evidence without borrowing mutable data.

        A warm selected-owner reader needs neither a new decoded JSON tree
        nor another normalization pass. The normal full cold validation and
        digest/stamp checks still hold; selected class/asset readers must
        independently verify their actual bytes against these member hashes.
        """
        release = cls(path, normalize=False, _members_only=True)
        return ReleaseMembers(release.source_path, release.sha256, release.hashes)

    @classmethod
    def visit_members(cls, path, visit):
        """Visit verified class/asset/mixin bytes without cloning decoded data rows."""
        release = cls(path, visit, normalize=False, _members_only=True)
        return ReleaseMembers(release.source_path, release.sha256, release.hashes)

    @classmethod
    def visit_many(cls, path, visitors, *, basin_bucket=None, normalize=True, inventory_progression=False):
        """Fan out one verified archive pass across multiple visitors."""
        return cls(path, _MultiVisitor(visitors), basin_bucket=basin_bucket,
                   normalize=normalize, inventory_progression=inventory_progression)

    def __init__(self, path, visit=None, *, basin_bucket=None, normalize=True, inventory_progression=False,
                 _members_only=False):
        if _members_only and (basin_bucket is not None
                              or normalize is not False or inventory_progression is not False):
            raise ValueError("member receipt does not normalize data")
        self.source_path = Path(path)
        self.data = ResourceRows()
        self.issues = {}
        self.converted = {}
        self.basin_bucket = basin_bucket
        self.hashes = {}
        with open(path, "rb") as source:
            stamp = _release_stamp(source)
            self.sha256 = hashlib.file_digest(source, "sha256").hexdigest()
            if _release_stamp(source) != stamp:
                raise ValueError("release changed during initial digest")
            cache = _RELEASE_REUSE.get()
            # Normalization options are part of identity. Unreviewed option
            # types continue down the existing uncached path.
            key = ((self.sha256, basin_bucket, normalize, inventory_progression)
                   if type(basin_bucket) in {type(None), int}
                   and type(normalize) is bool and type(inventory_progression) is bool else None)
            if cache is not None and key is not None:
                raw_key = (self.sha256,)
                if _members_only:
                    found_hashes = None
                    mcache = _MEMBER_RECEIPT_REUSE.get()
                    with _RELEASE_CACHE_LOCK:
                        for receipt in (key, raw_key):
                            if receipt in cache:
                                found_hashes = cache[receipt][-1].copy()
                                cache.move_to_end(receipt)
                                if raw_key in cache:
                                    cache.move_to_end(raw_key)
                                break
                        if found_hashes is None and mcache is not None and self.sha256 in mcache:
                            found_hashes = mcache[self.sha256].copy()
                            mcache.move_to_end(self.sha256)
                    if found_hashes is not None:
                        self.hashes = found_hashes
                        if visit:
                            _replay_release_visit(source, self, visit)
                        if _release_stamp(source) != stamp:
                            raise ValueError("release changed during cached analysis")
                        return
                with _RELEASE_CACHE_LOCK:
                    restored = _restore_release(cache, key, self)
                    if restored and raw_key in cache:
                        cache.move_to_end(raw_key)
                if restored:
                    if visit:
                        _replay_release_visit(source, self, visit)
                    if _release_stamp(source) != stamp:
                        raise ValueError("release changed during cached analysis")
                    return
                with _RELEASE_CACHE_LOCK:
                    restored_raw = _restore_raw_release(cache, raw_key, self, normalize, inventory_progression)
                if restored_raw:
                    if visit:
                        _replay_release_visit(source, self, visit)
                    if _release_stamp(source) != stamp:
                        raise ValueError("release changed during cached analysis")
                    with _RELEASE_CACHE_LOCK:
                        _remember_release(cache, key, self)
                    return
            if key is not None and _load_jar_disk_cache(key, self, stamp[2]):
                if visit:
                    _replay_release_visit(source, self, visit)
                if _release_stamp(source) != stamp:
                    raise ValueError("release changed during cached analysis")
                if cache is not None:
                    with _RELEASE_CACHE_LOCK:
                        _remember_member_receipt(cache, self.sha256, self.hashes)
                        if not _members_only:
                            _remember_release(cache, key, self)
                return
            # Keep only bounded, ordered raw data rows while the full archive
            # is validated. Cold uncached readers retain no additional rows.
            rows = [] if cache is not None and key is not None else None
            row_weight = 0
            class_paths, manifests = [], []
            source.seek(0)
            with zipfile.ZipFile(source) as jar:
                entries = jar.infolist()
                if len(entries) > MAX_ENTRIES or sum(e.file_size for e in entries) > MAX_TOTAL:
                    raise ValueError(f"{path}: archive exceeds import limits")
                # Legacy Create Fabric also writes droplets inside ingredients and results.
                fabric = "fabric.mod.json" in jar.namelist()
                self.inline_bucket = basin_bucket if fabric else 1000
                seen = set()
                for entry in entries:
                    if entry.is_dir():
                        continue
                    name = entry.orig_filename
                    if len(name) > 1024 or entry.file_size > MAX_MEMBER or "\0" in name or "\\" in name:
                        raise ValueError(f"invalid or oversized member {name!r}")
                    if name in seen:
                        raise ValueError(f"{path}: duplicate ZIP entry {name!r}")
                    seen.add(name)
                    kind = category(name)
                    if kind == "class":
                        class_paths.append(name)
                    elif kind == "other" and name.upper() == port_classfile.MANIFEST_PATH:
                        manifests.append(name)
                    raw = jar.read(entry)
                    if visit and kind in {"class", "assets", "mixin"}:
                        visit(kind, name, raw)
                    if kind == "data":
                        # Canonical collisions must replay in actual ZIP order.
                        # A raw receipt keeps the original semantic digest (or
                        # invalid-data raw digest), never a normalized value.
                        name, value, digest, issue = _release_data_evidence(name, raw)
                        if rows is not None:
                            row_weight += 416 + 2 * len(name) + len(raw) + 2 * len(issue or "")
                            if row_weight > MAX_REUSE_ESTIMATE:
                                rows = None
                            else:
                                try:
                                    rows.append((name, raw, digest, issue))
                                except MemoryError:
                                    rows = None
                        self._accept_data(name, raw, value, digest, issue, normalize, inventory_progression)
                    else:
                        self.hashes[kind, name] = hashlib.sha256(raw).hexdigest()
            if _release_stamp(source) != stamp:
                raise ValueError("release changed during analysis")
            # The complete verified original scan supplies the class-only
            # inventory; later compiler passes need not walk all resource keys.
            try:
                self.hashes = port_classfile.IndexedReleaseHashes(self.hashes,
                    index=port_classfile.index_class_members(class_paths, manifests))
            except MemoryError:
                # Optional indexing is not release validation. The original
                # caller-owned hash map still supports the exact fallback.
                pass
            if key is not None:
                # Re-verify source before committing to either memory or disk cache.
                source.seek(0)
                if (hashlib.file_digest(source, "sha256").hexdigest() != self.sha256
                        or _release_stamp(source) != stamp):
                    raise ValueError("release changed during cached analysis")
                if cache is not None:
                    with _RELEASE_CACHE_LOCK:
                        if rows is not None:
                            _remember_raw_release(cache, (self.sha256,), self, fabric, rows, row_weight)
                        _remember_member_receipt(cache, self.sha256, self.hashes)
                        _remember_release(cache, key, self)
                _save_jar_disk_cache(key, self, class_paths, manifests, stamp[2])

    def _accept_data(self, name, raw, value, digest, issue, normalize, inventory_progression):
        kind = "data"
        if issue is not None:
            # A broken worldgen file must not hide unrelated recipes.
            self.issues[name] = issue
        previous = self.hashes.get((kind, name))
        if previous and previous != digest:
            self.issues[name] = "conflicting plural and singular resources"
            digest = hashlib.sha256((previous + digest).encode()).hexdigest()
        kind_path = name.split("/")[1:3]
        if normalize and (kind_path[0] in ("recipe", "advancement", "loot_table")
                          or kind_path in (["tags", "item"], ["tags", "block"])):
            try:
                if kind_path[0] == "advancement":
                    import port_unlocks
                    if port_unlocks.recipe_unlock(name, value):
                        target = port_unlocks.target(name, value)
                    elif inventory_progression and port_unlocks.inventory_progress(name, value):
                        target = port_unlocks.progress_data(name, value)
                    else:
                        target = value
                elif kind_path[0] == "recipe":
                    target = target_recipe(value, self.basin_bucket, inline_bucket=self.inline_bucket)
                elif kind_path[0] == "loot_table":
                    target = target_loot(value)
                else:
                    target = target_tag(value)
            except ValueError as error:
                self.issues.setdefault(name, str(error))
                target = value
            if target != value:
                raw = (json.dumps(target, indent=2, ensure_ascii=False) + "\n").encode()
                value, self.converted[name] = decode(raw, name)
        if kind_path[0] == "recipe" and isinstance(value, dict):
            if error := opaque_condition_reason(value):
                self.issues.setdefault(name, error)
        self.data[name] = (value, raw)
        self.hashes[kind, name] = digest

    def resolve_entity_tag_comments(self, exact_paths):
        """Resolve only exact reviewed pairs, against this release's verified archive.

        Normalized, raw and member-only caches intentionally do not remember a ZIP
        alias's original spelling. Reopen only when a selected real conflict exists;
        never change cached rows or infer the singular spelling from ZIP order.
        """
        pending = {key for key in exact_paths
                   if self.issues.get(key) == "conflicting plural and singular resources"
                   and key.split("/")[1:3] == ["tags", "entity_type"]}
        if not pending:
            return
        choices = {}
        with self.source_path.open("rb") as source:
            stamp = _release_stamp(source)
            if hashlib.file_digest(source, "sha256").hexdigest() != self.sha256:
                raise ValueError("release changed before entity tag review")
            source.seek(0)
            with zipfile.ZipFile(source) as jar:
                # Original intake hashes collisions in central-directory order,
                # not local-header offset order (an archive need not sort them alike).
                wanted = {"data/" + name for name in pending}
                wanted.update("data/" + name.replace("/tags/entity_type/", "/tags/entity_types/", 1)
                              for name in pending)
                ordinal = {entry.orig_filename: i for i, entry in enumerate(jar.infolist())
                           if entry.orig_filename in wanted}
                for name in sorted(pending):
                    ns, _, _, tail = name.split("/", 3)
                    singular = "data/" + name
                    plural = f"data/{ns}/tags/entity_types/{tail}"
                    try:
                        members = sorted((jar.getinfo(singular), jar.getinfo(plural)),
                                         key=lambda info: ordinal[info.orig_filename])
                    except KeyError:
                        continue
                    # The full intake already validated archive bounds and names.
                    # Strictly compare the two exact source rows with their canonical receipt.
                    pairs = []
                    for member in members:
                        raw = jar.read(member)
                        verified_name, value, digest, issue = _release_data_evidence(member.orig_filename, raw)
                        if verified_name != name or issue is not None:
                            break
                        pairs.append((member.orig_filename, value, raw, digest))
                    if len(pairs) != 2:
                        continue
                    (_, first, _, d1), (_, second, _, d2) = pairs
                    if (hashlib.sha256((d1 + d2).encode()).hexdigest() != self.hashes.get(("data", name))
                            or not comment_only_entity_alias(name, first, second)):
                        continue
                    choices[name] = next((value, raw, digest) for original, value, raw, digest in pairs
                                         if original == singular)
            if _release_stamp(source) != stamp:
                raise ValueError("release changed during entity tag review")
        for name, (value, raw, digest) in choices.items():
            self.data[name] = (value, raw)
            self.hashes["data", name] = digest
            del self.issues[name]

    def changes(self, before):
        previous = before.hashes if before else {}
        for key in sorted(self.hashes.keys() | previous.keys()):
            if self.hashes.get(key) != previous.get(key):
                change = "removed" if key not in self.hashes else "changed" if key in previous else "added"
                yield {"kind": key[0], "path": key[1], "change": change}


def tag_member(entry):
    """Return the canonical name and required flag of a literal or nested tag member."""
    from port_crafting import item
    required = True
    if isinstance(entry, dict) and entry.keys() <= {"id", "required"}:
        required = entry.get("required", True)
        entry = entry.get("id")
    if not isinstance(entry, str) or not isinstance(required, bool) or len(entry) > 1024:
        raise ValueError("invalid tag member")
    prefix = "#" if entry.startswith("#") else ""
    name = entry.removeprefix("#")
    return prefix + item(name if ":" in name else "minecraft:" + name), required


def extend_tag(path, source, local, previous=None):
    """Merge only additive changes into a reviewed, possibly hand-edited local tag."""
    def members(value):
        if problem := reason(path, value, set()):
            raise ValueError(problem)
        result = {}
        for entry in value["values"]:
            key, required = tag_member(entry)
            if result.setdefault(key, required) != required:
                raise ValueError("conflicting tag requirements")
        return result

    desired = members(source)
    present = members(local)
    if previous is not None:
        old = members(previous)
        if old.items() - desired.items():
            raise ValueError("review removed or changed tag members")
        if old.items() - present.items():
            raise ValueError("review omitted tag members")
    if any(desired[key] != present[key] for key in desired.keys() & present.keys()):
        raise ValueError("conflicting tag requirements")
    additions = []
    for entry in source["values"]:
        key, required = tag_member(entry)
        if key not in present:
            additions.append(entry)
            present[key] = required
    return additions


def reason(name, value, recipe_types, maps=None, *, inventory_progression=False):
    kind = name.split("/")[1]
    if kind == "data_maps":
        return port_data_maps.reason(value, (maps or {}).get(name))
    if kind == "advancement":
        import port_unlocks
        if inventory_progression and port_unlocks.inventory_progress(name, value):
            try:
                port_unlocks.progress_data(name, value)
            except ValueError as error:
                return str(error)
            return None
        if not port_unlocks.recipe_unlock(name, value):
            return "review advancement"
        try:
            port_unlocks.target(name, value)
        except ValueError as error:
            return str(error)
        return None
    if kind not in {"recipe", "tags", "loot_table", "curios"}:
        return f"review {kind}"
    if not isinstance(value, dict):
        return "expected a JSON object"
    if kind == "recipe" and (error := opaque_condition_reason(value)):
        return error
    if value.keys() & CONDITIONS:
        return "loader conditions"
    if kind == "recipe":
        recipe = value.get("type")
        if not isinstance(recipe, str) or recipe not in VANILLA_RECIPES | recipe_types:
            return f"review recipe type {recipe!r}"
        if recipe == "minecraft:stonecutting" or recipe in STATIONS:
            from port_crafting import simple_result, stonecut_result
            try:
                if recipe in STATIONS:
                    station(value)
                    simple_result(value)
                else:
                    stonecut_result(value)
            except ValueError as error:
                return str(error)
    elif kind == "curios":
        if name.split("/")[2] == "slots":
            from port_curios import addition
            return None if addition(name, value) else "review Curios slot definition"
        slots = value.get("slots")
        if (name.split("/")[2] != "entities" or set(value) != {"entities", "slots"}
                or value["entities"] not in (["minecraft:player"], ["player"])
                or not isinstance(slots, list) or not slots
                or not all(isinstance(s, str) and identifier(s) for s in slots)
                or len(set(slots)) != len(slots)):
            return "review Curios declaration"
    elif kind == "tags":
        if len(name.split("/")) < 4 or not isinstance(value.get("values"), list):
            return "invalid tag"
        if value.keys() - {"values", "replace", "__comment"} or not isinstance(value.get("__comment", ""), str):
            return "extended tag"
        if not isinstance(value.get("replace", False), bool) or value.get("replace"):
            return "review tag replacement"
        try:
            for entry in value["values"]:
                tag_member(entry)
        except ValueError:
            return "invalid tag member"
    elif kind == "loot_table":
        if not isinstance(value.get("pools"), list):
            return "review loot table"
    return None


def linked_data_entry(entry, *, windows):
    # Windows junctions are reparse points, not necessarily ordinary symlinks.
    # Inspect the directory entry itself, never ask for its target's metadata.
    return entry.is_symlink() or (windows and bool(
        entry.stat(follow_symlinks=False).st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT))


def _local_tag_roots(root, registry, *, windows):
    """Find only namespace/tag-registry subtrees before the normal guarded walk."""
    if not isinstance(registry, str) or not identifier(registry):
        raise ValueError("invalid tag registry")
    if windows and root.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        raise ValueError(f"linked or indirect data directory {root}")
    with os.scandir(root) as entries:
        for entry in entries:
            if linked_data_entry(entry, windows=windows):
                raise ValueError(f"linked or indirect data path {entry.path}")
            if not entry.is_dir(follow_symlinks=False):
                continue
            tags = safe_path(Path(entry.path) / "tags", directory=True)
            if not tags.is_dir():
                continue
            if windows and tags.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
                raise ValueError(f"linked or indirect data directory {tags}")
            for kind in (registry, registry + "s"):
                directory = safe_path(tags / kind, directory=True)
                if directory.is_dir():
                    yield str(directory)


def local_data(port, *, tag_registry=None):
    root = safe_path(port / "resources/data", directory=True)
    if not root.is_dir():
        return {}
    files = {}
    sep = os.sep
    windows = os.name == "nt"
    root_str = str(root)
    prefix_len = len(root_str) + 1
    stack = ([root_str] if tag_registry is None
             else list(_local_tag_roots(root, tag_registry, windows=windows)))
    while stack:
        cur = stack.pop()
        directory = Path(cur)
        # Preserve the scandir inventory, but apply the existing no-link
        # policy *before* enumerating every directory, including the root.
        if cur != root_str:
            safe_path(directory, directory=True)
        if windows and directory.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            raise ValueError(f"linked or indirect data directory {directory}")
        with os.scandir(cur) as it:
            for entry in it:
                if linked_data_entry(entry, windows=windows):
                    raise ValueError(f"linked or indirect data path {entry.path}")
                if entry.is_dir(follow_symlinks=False):
                    stack.append(entry.path)
                elif entry.name.endswith(".json"):
                    if not entry.is_file(follow_symlinks=False):
                        raise ValueError(f"not a regular data file {entry.path}")
                    rel = entry.path[prefix_len:]
                    if sep != "/":
                        rel = rel.replace(sep, "/")
                    name = canonical(rel)
                    if name in files:
                        raise ValueError(f"{port}: duplicate data alias {name}")
                    files[name] = Path(entry.path)
    return files


def safe_path(path, *, directory=False):
    # Do not follow a link into another port or a directory outside the checkout.
    if path.resolve() != path.absolute() or any(p.is_symlink() for p in (path, *path.parents)):
        raise ValueError(f"linked or indirect output path {path}")
    if directory and path.exists() and not path.is_dir():
        raise ValueError(f"not a directory {path}")
    if not directory and path.exists() and not path.is_file():
        raise ValueError(f"not a regular file {path}")
    return path


def sibling_release_path(jar, name, digest):
    """Resolve one explicit companion release file, never an ambient classpath."""
    if (not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.+()-]*\.jar", name)
            or not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest)):
        raise ValueError("invalid dependency release pin")
    path = safe_path(Path(os.path.abspath(Path(jar).parent)) / name)
    if not path.is_file() or path == Path(jar).resolve():
        raise ValueError("missing separate pinned dependency " + name)
    return path


def plan(release, before, port, selected, recipe_types, *, inventory_progression=False):
    import port_unlocks
    local = local_data(port) if port else {}
    maps = port_data_maps.reviewed(port)
    selected = list(selected)
    selected_paths = set(selected)
    for name in selected:
        original = release.hashes.get(("data", name))
        new = release.converted.get(name, original)
        old = before.converted.get(name, before.hashes.get(("data", name))) if before else None
        current = None
        if name in local:
            current = decode(safe_path(local[name]).read_bytes(), name)[1]
        if name in release.issues:
            state = release.issues[name]
        elif not new:
            state = "retired" if current else "absent"
        elif current == new:
            state = (port_data_maps.reason(release.data[name][0], maps[name]) if name in maps else None) or "match"
        elif current and current == original and name in release.converted:
            state = reason(name, release.data[name][0], recipe_types, maps, inventory_progression=inventory_progression) or "update"
        elif current and current != old:
            state = "local edit"
        elif old and not current:
            state = "local omission"
        else:
            state = reason(name, release.data[name][0], recipe_types, maps, inventory_progression=inventory_progression) or ("update" if current else "add")
        if state in ("add", "update", "match") and port_unlocks.recipe_unlock(name, release.data[name][0]):
            keys = port_unlocks.reward_paths(release.data[name][0])
            if any(key not in local and key not in selected_paths for key in keys):
                state = "missing staged reward" if state == "match" else "select or stage the recipe reward"
            else:
                for key in keys:
                    source = release.data.get(key, (None,))[0]
                    target = decode(safe_path(local[key]).read_bytes(), key)[0] if key in local else source
                    if any(not isinstance(v, dict) or condition_fields(v) for v in (source, target)):
                        state = "review conditional or external recipe reward"
                        break
        if inventory_progression and state in ("add", "update", "match") and port_unlocks.inventory_progress(name, release.data[name][0]):
            def available(key):
                if key in selected_paths and key not in release.issues:
                    return release.data.get(key, (None,))[0]
                return None
            def current_data(key):
                return decode(safe_path(local[key]).read_bytes(), key)[0] if key in local else None
            state = port_unlocks.progress_parent(name, release.data[name][0], available, current_data) or state
        yield {"path": name, "status": state}, local.get(name)


def changed_files(files, previous, write):
    changed = {}
    for path, updated in files.items():
        current = safe_path(path).read_bytes().replace(b"\r\n", b"\n") if path.exists() else None
        if updated.replace(b"\r\n", b"\n") == current:
            continue
        if write and path in previous and current is None:
            raise ValueError(f"{path}: previous file is missing locally")
        if write and current is not None:
            if path not in previous or current != previous[path].replace(b"\r\n", b"\n"):
                raise ValueError(f"{path}: edited or lacks a matching --against release")
        changed[path] = updated
    return changed


def write_files(files, *, missing_only=False):
    for path in files:
        safe_path(path)
    for path, raw in files.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = tempfile.NamedTemporaryFile(dir=path.parent, delete=False)
        temp = Path(tmp.name)
        try:
            with tmp:
                tmp.write(raw)
            if missing_only:
                # Publish a complete file atomically without overwriting a
                # local file created after the caller's input snapshot.
                try:
                    os.link(temp, path)
                except FileExistsError:
                    if safe_path(path).read_bytes() != raw:
                        raise ValueError(f"{path}: initial generation refuses local edits")
            else:
                os.replace(temp, path)
        finally:
            temp.unlink(missing_ok=True)


def scaffold(port):
    crate = port.name
    if not re.fullmatch(r"[a-z][a-z0-9_-]{0,62}", crate) or not identifier(crate):
        raise ValueError(f"invalid crate name {crate!r}")
    if port.exists():
        raise ValueError(f"port already exists: {port}")
    manifest = f'''[package]
name = "{crate}"
version = "0.1.0"
edition.workspace = true
license.workspace = true
publish = false

[lib]
crate-type = ["cdylib"]

[dependencies]
moddedmc-api.workspace = true
'''
    source = b'''use moddedmc_api::{InterfaceUnavailable, Mod, RegistrationError, Registry};

struct Port;

impl Mod for Port {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        Ok(())
    }

    fn register(&self, _registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        Ok(())
    }
}

moddedmc_api::export_mod!(Port);
'''
    return {port / "Cargo.toml": manifest.encode(), port / "src/lib.rs": source}


def summary(report):
    def counts(values):
        return ", ".join(f"{n} {key}" for key, n in sorted(Counter(values).items())) or "none"

    print("Source SHA-256:", report["sha256"])
    print("Changed entries:" if report["against"] else "Release entries:",
          counts(entry["kind"] for entry in report["changes"]))
    print("Selected data:", counts(row["status"] for row in report["data"]))
    if "compat_tags" in report:
        for row in report["compat_tags"]["tags"][:10]:
            print(row["path"], row.get("reason", "needed by " + ", ".join(row["consumers"][:3])))
    if "accessories" in report:
        print("Accessory checks:", len(report["accessories"]))
    if report["converted"]:
        print("26.3 recipe conversions:", len(report["converted"]))
    for category in ("class", "mixin", "nested"):
        entries = [entry["path"] for entry in report["changes"] if entry["kind"] == category]
        if category == "class" and "methods" in report:
            port_classfile.summarize(report["methods"])
            entries = [name for name in entries if report["methods"][name]["status"] != "normalized"]
        if entries:
            print(f"Review {category}:", ", ".join(entries[:5]), "..." if len(entries) > 5 else "")
    for row in [r for r in report["data"] if r["status"] not in ("match", "add", "update")][:10]:
        print(f"{row['status']}: {row['path']}")
    for key, label in [("crafts", "Crafting"), ("cuts", "Stonecutter"), ("cooks", "Cooking"),
                       ("basins", "Basin"), ("transfers", "Bottling"), ("grinds", "Grinding"), ("fans", "Fan"), ("depots", "Depot"),
                       ("mechanical", "Mechanical crafting"), ("pots", "Cooking pot"), ("boards", "Cutting board"),
                       ("smiths", "Smithing")]:
        if key not in report:
            continue
        print(f"{label} checks:", len(report[key]), "skipped:", len(report["skipped"]))
        if "previous_matches" in report:
            print("Already matched in previous run:", len(report["previous_matches"]))
        for case in report["skipped"][:5]:
            print(f"{case['path']}: {case['reason']}")
    print("Use --json for the full list. Data matches do not verify Java behavior.")


def run(args):
    if policy := getattr(args, "basin_thermal", None):
        if policy.stat().st_size > 16_384:
            raise ValueError("basin thermal provider policy exceeds 16 KiB")
        args.basin_thermal_sources = thermal_sources(decode(policy.read_bytes(), policy)[0])
    after = Release(args.jar, basin_bucket=args.basin_bucket, inventory_progression=args.inventory_progression)
    before = Release(args.against, basin_bucket=args.basin_bucket, inventory_progression=args.inventory_progression) if args.against else None
    if args.resolve_entity_tag_comments:
        if not args.select or any(canonical(path) != path or path.split("/")[1:3] != ["tags", "entity_type"]
                                  for path in args.select):
            raise ValueError("expected exact --select paths for reviewed entity tag aliases")
        after.resolve_entity_tag_comments(args.select)
        if before:
            before.resolve_entity_tag_comments(args.select)
    changes = list(after.changes(before))
    data = [entry["path"] for entry in changes if entry["kind"] == "data"]
    selected = set()
    if args.reviewed_maps:
        args.select = list(port_data_maps.reviewed(args.port))
        if not args.select:
            raise ValueError(f"expected {port_data_maps.FILE} in {args.port}")
    for pattern in args.select or ["*"]:
        found = fnmatch.filter(data, pattern)
        if args.select and not found and not (before and fnmatch.filter(after.data, pattern)):
            raise ValueError(f"no release data matched {pattern!r}")
        selected.update(found)
    selected = sorted(selected)
    if args.extend_tags and any(name.split("/")[1] != "tags" for name in selected):
        raise ValueError("--extend-tags only accepts tag files")
    report = {"sha256": after.sha256, "against": before.sha256 if before else None,
              "changes": changes, "data": []}
    if args.compat_tags:
        from port_tags import compatibility
        current, results = args.compat_tags
        report["compat_tags"] = compatibility(after, Release(current), results, args.port, selected)
        selected = [row["path"] for row in report["compat_tags"]["tags"] if "reason" not in row]
        report["data"] = [dict(path=row["path"], status=row["reason"])
                          for row in report["compat_tags"]["tags"] if "reason" in row]
    report["converted"] = sorted(set(selected) & after.converted.keys())
    if args.methods:
        methods = port_classfile.MethodDiff()
        report["methods"] = methods.collect(args.against, args.jar, before, after, changes)
        methods.finish()
    files = {}
    if args.init:
        files.update(scaffold(args.port))
    elif args.port and not (args.port / "Cargo.toml").is_file():
        raise ValueError("expected a port with Cargo.toml (use --init for a new port)")
    blocked = bool(report["data"])
    for row, local in plan(after, before, args.port, selected, set(args.recipe_type), inventory_progression=args.inventory_progression):
        report["data"].append(row)
        name = row["path"]
        if args.extend_tags and local and row["status"] in {"local edit", "update"}:
            raw = safe_path(local).read_bytes()
            current = decode(raw, name)[0]
            try:
                if before and name in before.issues:
                    raise ValueError(before.issues[name])
                old = before.data[name][0] if before and name in before.data else None
                additions = extend_tag(name, after.data[name][0], current, old)
            except ValueError as error:
                row["status"] = str(error)
                blocked = True
                continue
            row.update(status="update" if additions else "match", additions=additions)
            if args.write and additions:
                current["values"].extend(additions)
                style = {"separators": (",", ":")} if b"\n" not in raw.strip() else {"indent": 2}
                files[local] = (json.dumps(current, **style) + "\n").encode()
            continue
        if row["status"] in ("add", "update"):
            if args.write:
                files[local or args.port / "resources/data" / name] = after.data[name][1]
        elif row["status"] not in ("match", "absent"):
            blocked = True
    for key, destination in (("cuts", args.stonecut), ("cooks", args.cook), ("basins", args.basin),
                             ("transfers", args.bottling), ("grinds", args.grind), ("fans", args.fan), ("depots", args.depot),
                             ("applications", args.apply_block), ("mechanical", args.mechanical),
                             ("pots", args.pot), ("boards", args.board),
                             ("smiths", args.smith), ("crafts", args.craft)):
        if not destination:
            continue
        from port_crafting import scenario
        if destination.exists() or destination.suffix != ".txt":
            raise ValueError("scenario needs a new .txt file")
        if args.loaded_mods is not None:
            from port_conditions import mod_list
            from port_recipes import resolve_conditions
            mods = mod_list(args.loaded_mods)
            decisions = resolve_conditions(after, selected, mods, args.basin_bucket)
            report.update(loaded_mods=sorted(mods), conditions=decisions)
            for name, decision in decisions.items():
                if not decision["active"]:
                    after.issues[name] = "inactive recipe for selected mods"
        loader = Release(args.ingredient_tags) if args.ingredient_tags else None
        if loader is not None:
            report["ingredient_tags_sha256"] = loader.sha256
        script, cases, skipped, matched = scenario(args, after, selected, CONDITIONS, loader=loader)
        files[destination] = script.encode()
        report[key] = cases
        report["skipped"] = skipped
        if args.retry_failed:
            report["previous_matches"] = matched
    if args.wear:
        from port_curios import scenario
        if args.wear.exists() or args.wear.suffix != ".txt":
            raise ValueError("scenario needs a new .txt file")
        if blocked or any(reason(name, after.data[name][0], set()) for name in selected):
            raise ValueError("review the selected accessory data before generating a scenario")
        extra = []
        for port, jar in args.wear_with:
            source = Release(jar)
            paths = sorted(accessory_resource_keys(source.data))
            for row, _ in plan(source, None, port, paths, set()):
                name = row["path"]
                if row["status"] != "match" or reason(name, source.data[name][0], set()):
                    raise ValueError(f"review {port.name} accessory resource {name}")
            extra.append((port.name, source, paths))
        if extra:
            report["wear_with"] = {name: source.sha256 for name, source, _ in extra}
        script, report["accessories"] = scenario(args.port.name, after, selected, extra)
        files[args.wear] = script.encode()
    if args.json:
        print(json.dumps(report, sort_keys=True, indent=2))
    else:
        summary(report)
    if args.check:
        return int(any(row["status"] not in ("match", "absent") for row in report["data"]))
    if args.write and blocked:
        print("Resolve or narrow the selection first. No files written.", file=sys.stderr)
        return 1
    write_files(files)
    return 0


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path, help="original release JAR")
    parser.add_argument("--against", type=Path, help="previous JAR, limit work to its delta")
    parser.add_argument("--methods", action="store_true", help="compare Java methods with --against using JDK 25+")
    parser.add_argument("--port", type=Path, help="Rust crate, e.g. mods/easy-villagers")
    parser.add_argument("--inventory-progression", action="store_true", help="adopt reviewed native inventory criteria and parent chains")
    parser.add_argument("--select", action="append", help="glob below data/ using singular names (repeatable)")
    parser.add_argument("--extend-tags", action="store_true", help="append reviewed missing tag members, keeping local additions")
    parser.add_argument("--resolve-entity-tag-comments", action="store_true",
                        help="review exact --select entity tag aliases differing only in __comment")
    parser.add_argument("--compat-tags", nargs=2, type=Path, metavar=("CURRENT_JAR", "RESULTS"),
                        help="select missing Forge tags backed by the current release and --verify-tags")
    parser.add_argument("--reviewed-maps", action="store_true",
                        help="select the registry maps declared in the port's data-map-rules.json")
    parser.add_argument("--recipe-type", action="append", default=[], help="allow a reviewed serializer")
    parser.add_argument("--basin-bucket", type=int, choices=(1000, 81000),
                        help="reviewed units per bucket for separate fluid_ingredients and inline Fabric fluids")
    parser.add_argument("--json", action="store_true", help="print every entry instead of a summary")
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--check", action="store_true", help="require selected data to match the port")
    action.add_argument("--write", action="store_true", help="apply all selected additions and clean updates")
    action.add_argument("--craft", type=Path, help="generate a server scenario from selected crafting recipes")
    parser.add_argument("--craft-debit", action="store_true",
                        help="also verify consumed inputs and returned containers in a Survival crafting table")
    parser.add_argument("--craft-missing", metavar="ITEM",
                        help="omit one matching vanilla ingredient from an isolated Survival table grid")
    parser.add_argument("--craft-remainder", action="append", default=[], metavar="ITEM=ITEM|none",
                        help="reviewed per-item crafting remainder for --craft-debit")
    action.add_argument("--stonecut", type=Path, help="check visible stonecutter choices and Survival outputs")
    action.add_argument("--smith", type=Path, help="check smithing transforms and consumption at a smithing table")
    action.add_argument("--cook", type=Path, help="check cooking time, consumption and outputs in ticking stations")
    action.add_argument("--pot", type=Path, help="check cooking time, consumption and output in Farmer's Delight pots")
    action.add_argument("--board", type=Path, help="check cutting board tools, ingredient debit, wear and outputs")
    parser.add_argument("--board-random", action="store_true",
                        help="also sample mixed guaranteed and single-item chance outputs with --board")
    action.add_argument("--basin", type=Path, help="check powered Create mixing and compacting recipes")
    action.add_argument("--bottling", type=Path, help="check Create spout and item drain transfers")
    action.add_argument("--grind", type=Path, help="check powered Create millstones and crushing wheels")
    action.add_argument("--fan", type=Path, help="check powered Create haunting and splashing")
    action.add_argument("--mechanical", type=Path, help="check powered Create mechanical crafting grids")
    action.add_argument("--depot", type=Path, help="check powered Create pressing, cutting and deploying")
    action.add_argument("--apply-block", type=Path, help="check Create item application on a placed block in Survival")
    parser.add_argument("--shared-state", help="properties to preserve in --apply-block, e.g. facing=west,waterlogged=true")
    action.add_argument("--wear", type=Path, help="equip and retrieve each item from a Curios slot")
    parser.add_argument("--wear-with", nargs=2, type=Path, action="append", default=[],
                        metavar=("PORT", "JAR"), help="include another release-matched add-on in --wear")
    parser.add_argument("--filtered-pack", type=Path, help="test only recipes retained in a host-filtered pack")
    parser.add_argument("--loaded-mods", help="evaluate known recipe conditions for a scenario using Java mod IDs")
    parser.add_argument("--polymorph", action="store_true", help="load Polymorph and choose each recipe by ID")
    parser.add_argument("--craft-at", choices=sorted(CRAFT_MENUS),
                        help="exercise --craft recipes through a native mod's 3x3 menu")
    parser.add_argument("--retry-failed", type=Path, help="retry only failures from a scenario.ps1 console transcript")
    parser.add_argument("--partial", action="store_true", help="report and skip unsupported recipe checks")
    parser.add_argument("--init", action="store_true", help="also create a new recipe-only Rust crate")
    parser.add_argument("--mod", action="append", default=[], help="extra package to load in the scenario")
    parser.add_argument("--ingredient", action="append", default=[], help="scenario tag example, e.g. minecraft:planks=minecraft:oak_planks")
    parser.add_argument("--ingredient-tags", type=Path, metavar="JAR",
                        help="exercise direct alternatives and loader tag members in --craft scenarios")
    parser.add_argument("--fluid", action="append", default=[], help="basin fluid tag example, e.g. c:milk=minecraft:milk")
    parser.add_argument("--basin-thermal", type=Path, metavar="JSON",
                        help="reviewed cooled/frozen block states for --basin checks")
    parser.add_argument("--item-alias", action="append", default=[], help="stonecutting or cooking test input only, old:id=new:id")
    args = parser.parse_args(argv)
    if args.methods and not args.against:
        parser.error("--methods requires --against")
    scenario = (args.craft or args.stonecut or args.smith or args.cook or args.basin or args.grind
                or args.bottling or args.fan or args.depot or args.apply_block or args.mechanical or args.pot or args.board)
    if args.board_random and not args.board:
        parser.error("--board-random requires --board")
    if args.shared_state is not None and not args.apply_block:
        parser.error("--shared-state requires --apply-block")
    if args.inventory_progression and (not args.port or not args.select or args.init or scenario or args.wear):
        parser.error("--inventory-progression requires --port and --select without another generator")
    if args.extend_tags and (not args.port or not args.select or args.init or scenario or args.wear):
        parser.error("--extend-tags needs --select and an existing --port, without scenarios")
    if args.compat_tags and (not args.port or args.against or args.extend_tags or args.init or scenario or args.wear):
        parser.error("--compat-tags needs an existing --port without other import modes")
    if args.wear_with and not args.wear:
        parser.error("--wear-with requires --wear")
    if args.wear and args.against:
        parser.error("--wear needs complete accessory declarations, omit --against")
    if (args.write or args.check or scenario or args.wear) and not args.port:
        parser.error("writes, checks and scenarios require --port")
    if args.reviewed_maps and (not args.port or args.select or args.init or args.compat_tags
                               or args.extend_tags or scenario or args.wear):
        parser.error("--reviewed-maps needs an existing --port without other selection modes")
    if (args.write or scenario or args.wear) and not (args.select or args.reviewed_maps):
        parser.error("choose data with --select before writing")
    if args.init and (not args.write or args.against):
        parser.error("--init requires a full import with --write and no --against")
    if args.loaded_mods is not None and (not scenario or args.filtered_pack):
        parser.error("--loaded-mods requires a recipe scenario without --filtered-pack")
    if not scenario and (args.ingredient or args.mod or args.partial or args.filtered_pack):
        parser.error("scenario options require --craft, --stonecut, --smith, --cook, --pot, --board, --basin, --bottling, --grind, --fan, --depot, --apply-block or --mechanical")
    if args.polymorph and not (args.craft or args.smith or args.cook):
        parser.error("--polymorph requires --craft, --smith or --cook")
    if args.craft_at and (not args.craft or args.polymorph or args.retry_failed):
        parser.error("--craft-at requires --craft without --polymorph or --retry-failed")
    if args.craft_debit and (not args.craft or args.craft_at or args.retry_failed):
        parser.error("--craft-debit requires --craft at a vanilla table without --retry-failed")
    if args.craft_missing and (not args.craft or args.craft_at or args.polymorph or args.retry_failed):
        parser.error("--craft-missing requires --craft at a vanilla table without --polymorph or --retry-failed")
    if args.craft_remainder and not args.craft_debit:
        parser.error("--craft-remainder requires --craft-debit")
    if not args.craft and (args.retry_failed or args.ingredient_tags):
        parser.error("--retry-failed and --ingredient-tags require --craft")
    if args.item_alias and not (args.stonecut or args.cook):
        parser.error("--item-alias requires --stonecut or --cook")
    if args.fluid and not (args.basin or args.bottling):
        parser.error("--fluid requires --basin or --bottling")
    if args.basin_thermal and not args.basin:
        parser.error("--basin-thermal requires --basin")
    try:
        return run(args)
    except (OSError, ValueError, RuntimeError, zipfile.BadZipFile) as error:
        print(f"port-jar: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
