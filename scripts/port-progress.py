"""Measures how much of each original mod the Rust port has, for the progress site and its SVG chart.

For ports with verified release-pinned catalogs, compare registry declaration IDs with Rust source
or compare recipe-file IDs from a complete project-owner release receipt with the port's own recipe
files, without opening an original archive. Other ports retain a language-label or recipe-file
measurement from a cached release JAR, not a registry inventory. A source-name or recipe-file match
is not live native registration or recipe behavior acceptance. Status
(done / in progress / not started) comes from docs/BACKLOG.md, and the mechanics bar from the checklists
in docs/MECHANICS.md; only a full registry-catalog or recipe-file match with every mechanic ticked
can automatically mark a port done.

This measures content, not behaviour: a port can register every block and still lack mechanics.
Run from the repo root:
  python scripts/port-progress.py [out.svg] [--js site/coverage.js] [--cached-only]
    --cached-only: never acquire original archives; use only a preexisting exact-digest cache.
    An unavailable release/cache is unmeasured rather than zero or complete.
  python scripts/port-progress.py --private   refreshes docs/private-coverage.json from the private
                                              branches (needs the `private` remote); CI reads that file.
  python scripts/port-progress.py --check-releases [crate or slug ...] [--json]   metadata only
The Pages workflow always uses --cached-only. Release metadata lookup is separate from archive acquisition.
"""
import datetime
import hashlib
import io
import json
import os
import re
import stat
import subprocess
import sys
import tarfile
import zipfile
from contextlib import contextmanager
from html import escape
from pathlib import Path
from tempfile import TemporaryDirectory

# BACKLOG name, Modrinth slug (None when not on Modrinth),
# ported release number or Modrinth version ID (None: latest), mod id, crate
PORTS = [
    ("Alex's Caves", "alexs-caves", "2.0.2", "alexscaves", "alexscaves"),
    ("Alex's Mobs", "alexs-mobs", "1.22.9", "alexsmobs", "alexs-mobs"),
    ("Chunky", "chunky", "TixXfsPc", "chunky", "chunky"),
    ("Corpse", "corpse", "neoforge-1.1.22+26.4", "corpse", "corpse"),
    ("Create", "create", "6.0.10+mc1.21.1", "create", "create"),
    ("Create More Recipes", None, None, "cmr", "create-more-recipes"),
    ("Create: New Age", "create-new-age", "1.2.0+mc1.21.1", "create_new_age", "create-new-age"),
    ("Create: Central Kitchen", "create-central-kitchen", "2.6.2b", "create_central_kitchen", "create-central-kitchen"),
    ("Create: Copper and Zinc", "create-copper-zinc", "2.0.0", "create_copper_and_zinc", "create-copper-zinc"),
    ("Create: Enchantment Industry", "create-enchantment-industry", "mtiLMpfe", "create_enchantment_industry", "create-enchantment-industry"),
    ("Create Recycle Everything", None, None, "create_crush_everything", "create-recycle"),
    ("Create: Ultimate Factory", "create-ultimate-factory", "2.2.4", "create_ultimate_factory", "create-ultimate-factory"),
    ("Create Crafts & Additions", "createaddition", "neoforge-1.21.1-1.7.2", "createaddition", "createaddition"),
    ("Curios API", "curios", "17.0.2+26.3", "curios", "curios"),
    ("Easy Villagers", "easy-villagers", "neoforge-1.1.49+26.4", "easy_villagers", "easy-villagers"),
    ("Epic Knights", "epic-knights-shields-armor-and-weapons", "Vdzcp58k", "magistuarmory", "epic-knights"),
    ("Explorer's Compass", "explorers-compass", "26.3-3.3.2-neoforge", "explorerscompass", "compasses"),
    ("Farmer's Delight", "farmers-delight", "1.21.1-1.3.4", "farmersdelight", "farmersdelight"),
    ("L_Ender's Cataclysm", "l_enders-cataclysm", "3.33", "cataclysm", None),
    ("Legendary Monsters", "legendary-monsters", "2.2.4", "legendary_monsters", "legendary-monsters"),
    ("Lootr", "lootr", "rl0d9B7P", "lootr", "lootr"),
    ("Musket Mod", "musket-mod", "1.5.4", "musketmod", "musketmod"),
    ("Nature's Compass", "natures-compass", "26.3-3.3.1-neoforge", "naturescompass", "compasses"),
    ("Polymorph", "polymorph", "1.1.0+1.21.1", "polymorph", "polymorph"),
    ("Quark", "quark", "4.1-489", "quark", "quark"),
    ("Recruits", "villager-recruits", "1.15.2", "recruits", "recruits"),
    ("Refined Storage", "refined-storage", "kRu67Bk2", "refinedstorage", "refinedstorage"),
    ("Siege Weapons", "siegeweapons", "0.2.5", "siegeweapons", "siege-weapons"),
    ("Simple Storage Network", "simple-storage-network", "26.1.2-1.13.2", "storagenetwork", "storagenetwork"),
    ("Small Ships", "small-ships", "2.0.2-fabric-1.20.1", "smallships", "small-ships"),
    ("Sophisticated Backpacks", "sophisticated-backpacks", "26.3-3.26.23.2266", "sophisticatedbackpacks", "sophisticated-backpacks"),
    ("Sophisticated Storage", "sophisticated-storage", "26.3-1.5.137.2257", "sophisticatedstorage", "sophisticated-storage"),
    ("Steam 'n' Rails", "create-steam-n-rails", "1.7.4+forge-mc1.20.1", "railways", "railways"),
    ("Waystones", "waystones", "26.3.0.4+neoforge-26.3", "waystones", None),
    ("Saints Dragons", "saints-dragons", "0.9.88", "saintsdragons", "saints-dragons"),
]
JARS = Path("cache/port-jars")
# Ports whose code is private (asset licenses); measured from these branches by --private.
PRIVATE = {"Waystones": ("waystones", "private/sol/wcc-waystones-release-26303"),
           "L_Ender's Cataclysm": ("cataclysm", "private/main")}
PRIVATE_FILE = Path("docs/private-coverage.json")
REGISTRY_INDEX = Path("scripts/port-registry-catalogs.json")
REGISTRY_KINDS = {"block", "item", "entity"}
MAX_CATALOG_BYTES = 4 * 1024 * 1024
MAX_CATALOG_IDS = 100_000
# These public recipe-only ports use reviewed tracked receipts, never an archive fallback.
# A missing, malformed or stale receipt must not silently change their measurement basis.
RECIPE_CATALOG_PROJECTS = {
    "create_copper_and_zinc": "create-copper-zinc",
    "create_ultimate_factory": "create-ultimate-factory",
}
RECIPE_CATALOG_IDENTITY = {"namespace", "slug", "release", "release_id", "release_sha512", "source"}

# Recycle's published project is CurseForge, not a Modrinth slug. This separate
# fixed receipt is reviewed against the complete historical source comparison.
# The owner-local SHA-512 does not substitute for the tracked release SHA-1.
# The receipt binds the reviewed pin source revision/blob; the Pages sparse
# checkout deliberately does not need that historical inventory file.
RECYCLE_PORT = ("Create Recycle Everything", None, None, "create_crush_everything", "create-recycle")
RECYCLE_RECEIPT = Path("scripts/registry-catalogs/create-recycle-recipes-CF4714469.json")
RECYCLE_RECEIPT_SHA256 = "82606100c1623153d3959a2b7f2798e1e89cb231f79de3e4600a2534f3072f28"
RECYCLE_RELEASE = {
    "platform": "curseforge",
    "project": "create-recycle-everything",
    "file_id": 4714469,
    "version": "1.0.2",
    "filename": "create_recycle_1.0.2_forge_1.20.1.jar",
    "minecraft": "1.20.1",
    "loader": "forge",
    "tracked_release_sha1": {
        "digest": "e388ad4db938eaeddcaac49b49d5997794a3cfc8",
        "repository": "devmogged/moddedMC-rust",
        "revision": "9974f23584d988cfaf208a4fe5281e45f32b82a3",
        "path": "docs/STATE-IDS-INVENTORY.json",
        "blob": "6da3c5d6b3b334963e3cf3e14c45c61278874850"
    },
    "owner_local_sha512": {
        "digest": "782e0f16459df7d73706d7730393536ff95661e7fc1438f0ea7d0a660b37e06f978b3b0b11f7378cd440a32ebd881306dba8a2d37f1562f8227a242aefc9f94f",
        "issue": 1211,
        "comment": 7385608770
    }
}
RECYCLE_SOURCE = {
    "repository": "devmogged/moddedMC-rust",
    "revision": "2c1a5b33f857a3dcdca400b41a05e771e388b467",
    "issue": 1211,
    "pull_request": 1252,
    "comments": [
        7385608770,
        7385702911,
        7386392389,
        7386550412
    ]
}
RECYCLE_ROOTS = {
    "create": "82d63c8336150d6fe2060ca86459554e63fe45a1",
    "create_crush_everything": "790e1a9cec62e7b45f06bdeb7a65b2d60a03c9f3",
}
RECYCLE_OBSERVED_REVISION = "9974f23584d988cfaf208a4fe5281e45f32b82a3"

# The pinned releases retain translations that do not name their own registry entries.
NON_REGISTRY_TRANSLATIONS = {
    "alexscaves": {
        ("block", "cave_painting"),  # Shared name for the individually registered designs.
        ("item", "natures_compass_warning"),  # Action-bar message.
        ("item", "underground_cabin_explorer_map"),  # Name on a vanilla filled map.
    },
    # AMBlockRegistry has the two live leafcutter blocks, but none of the old pirate blocks.
    # Cachalot and giant squid use Forge PartEntity children, and the two item labels are tooltips.
    "alexsmobs": {
        ("block", name) for name in (
            "end_pirate_anchor", "end_pirate_anchor_winch", "end_pirate_door",
            "end_pirate_flag", "end_pirate_ship_wheel", "end_pirate_trapdoor",
            "phantom_sail", "spectre_sail",
            "purpur_planks", "purpur_planks_slab", "purpur_planks_stairs", "purpur_planks_wall",
        )
    } | {
        ("entity", "cachalot_part"), ("entity", "giant_squid_part"),
        ("item", "insulated_with_fur"), ("item", "stink_empty_inventory"),
    },
    # Create Crafts & Additions 1.7.2 retains four item translations absent from CAItems.
    "createaddition": {
        ("item", name) for name in ("brass_figurine", "bronze_rod", "copper_goblet", "gold_goblet")
    },
    # This is the formatted display name of corpse, not a separate entity type.
    "corpse": {("entity", "corpse_of")},
    # VillagerItem chooses this display name when its stored villager is a baby.
    "easy_villagers": {("item", "baby_villager")},
    # This legacy translation has no ModItems entry.
    "farmersdelight": {("item", "earthworm")},
    # Epic Knights 10.18 keeps these names for metals supplied by other mods.
    "magistuarmory": {("item", f"{metal}_ingot") for metal in ("bronze", "silver", "tin")},
    # The actual registered item is musket_upgrade_smithing_template.
    "musketmod": {("item", "musket_upgrade")},
    # Quark registers crystal_lamp blocks regardless of the recipe theme. The
    # other keys name a legacy vanilla remap, a retired block and a filled map.
    "quark": {("block", f"{color}_corundum_lamp") for color in (
        "black", "blue", "green", "indigo", "orange", "red", "violet", "white", "yellow",
    )} | {("block", "crafter"), ("block", "weather_sensor"), ("item", "biome_map")},
    # Fabric's ShipRegistry does not register either unused hull in 2.0.2.
    "smallships": {
        ("entity", "rowboat"), ("entity", "war_galley"),
    } | {
        ("item", f"{wood}_{hull}")
        for wood in ("acacia", "bamboo", "birch", "cherry", "dark_oak", "jungle", "mangrove", "oak", "spruce")
        for hull in ("rowboat", "war_galley")
    },
    # Waystones registers bound_scroll. The other key is a legacy translation.
    "waystones": {("item", "warp_scroll_bound")},
    # SsnRegistry has no controller. The book recipe produces patchouli:guide_book.
    "storagenetwork": {("block", "controller"), ("item", "network_book")},
    # The Fabric build shares these strings with NeoForge, which alone registers the debug stick.
    "refinedstorage": {("item", "color_and_item_name"), ("item", "debug_stick")},
    # The generic connector strings name its block entity; only wood-prefixed blocks and items are registered.
    "sophisticatedstorage": {("block", "storage_connector"), ("item", "storage_connector")},
}


def get(url, *, max_bytes=None):
    with TemporaryDirectory() as directory:
        output = Path(directory, "download")
        subprocess.run([
            "curl", "--ipv4", "--fail", "--silent", "--show-error", "--location",
            "--connect-timeout", "15", "--max-time", "180",
            "--retry", "2", "--retry-all-errors", "--user-agent", "moddedmc-port-progress",
            *(["--max-filesize", str(max_bytes)] if max_bytes is not None else []),
            "--output", str(output), url,
        ], check=True)
        return output.read_bytes()


def project_versions(slug):
    return json.loads(get(f"https://api.modrinth.com/v2/project/{slug}/version"))


def primary_file(version):
    files = version["files"]
    return next((f for f in files if f["primary"]), files[0])


def release_status(slug, pin, versions):
    # Modrinth version numbers can repeat across loaders. Only IDs identify a build.
    stable = [v for v in versions if v["version_type"] == "release" and v["status"] == "listed"]
    if not stable:
        return {"status": "no-stable-release"}
    latest = max(stable, key=lambda v: datetime.datetime.fromisoformat(v["date_published"].replace("Z", "+00:00")))
    matched = [v for v in versions if pin == v["id"]]
    if not matched:
        matched = [v for v in versions if pin == v["version_number"]]
    matches = [{"id": v["id"], "loaders": v["loaders"], "minecraft": v["game_versions"]} for v in matched]
    if pin is None:
        status = "unpinned"
    elif not matches:
        status = "missing-pin"
    elif latest["id"] not in {v["id"] for v in matched}:
        status = "different"
    elif len(matches) > 1:
        status = "ambiguous-pin"
    else:
        status = "current"
    file = primary_file(latest)
    return {"status": status, "matches": matches, "id": latest["id"], "version": latest["version_number"],
            "published": latest["date_published"], "loaders": latest["loaders"], "minecraft": latest["game_versions"],
            "url": f"https://modrinth.com/mod/{slug}/version/{latest['id']}",
            "filename": file["filename"], "sha512": file["hashes"]["sha512"]}


def check_releases(args):
    import argparse

    parser = argparse.ArgumentParser(prog="port-progress.py --check-releases",
                                     description="Compare progress pins with listed stable Modrinth releases.")
    parser.add_argument("ports", nargs="*", help="crate or Modrinth slug (default: all)")
    parser.add_argument("--json", action="store_true")
    options = parser.parse_args(args)
    wanted = set(options.ports)
    unknown = wanted - {key for _, slug, _, _, crate in PORTS for key in (slug, crate)}
    if unknown:
        parser.error("unknown crate or slug: " + ", ".join(sorted(unknown)))

    rows = []
    for name, slug, pin, ns, crate in PORTS:
        if wanted and slug not in wanted and crate not in wanted:
            continue
        row = {"name": name, "slug": slug, "crate": crate, "pin": pin}
        if not slug:
            row["status"] = "manual"
        else:
            try:
                spec = catalog_spec(slug, pin, ns)
                row.update(release_status(slug, spec["release_id"] if spec else pin, project_versions(slug)))
            except (OSError, subprocess.CalledProcessError, ValueError, TypeError, KeyError, IndexError) as error:
                row.update(status="error", error=str(error))
        rows.append(row)
        if not options.json:
            summary = f"{slug or crate}: {row['status']} (pin {pin or '-'})"
            if "id" in row:
                summary += (f"  {row['version']}  {','.join(row['loaders'])}  MC {','.join(row['minecraft'])}"
                            f"  {row['url']}")
            print(summary + ("  " + row["error"] if "error" in row else ""), flush=True)
            if len(row.get("matches", [])) > 1:
                for match in row["matches"]:
                    print(f"  {match['id']}  {','.join(match['loaders'])}  MC {','.join(match['minecraft'])}")
    if options.json:
        print(json.dumps(rows, indent=2))
    return int(any(row["status"] == "error" for row in rows))


class ReleaseUnavailable(Exception):
    """No source measurement can be attributed to the requested release."""


def pinned_release(pin, versions):
    # Exact build IDs outrank display versions; duplicated numbers are not unique builds.
    matches = [v for v in versions if pin == v["id"]]
    if not matches:
        matches = [v for v in versions if pin == v["version_number"]]
    if pin is None or len(matches) != 1:
        raise ReleaseUnavailable("missing or ambiguous release pin")
    return matches[0]


@contextmanager
def jar_for(slug, version, *, cached_only=False):
    if JARS.resolve() != JARS.absolute():
        raise ReleaseUnavailable("release archive cache is not a regular directory")
    if cached_only and not any(p.is_file() and not p.is_symlink() for p in JARS.glob("*.jar")):
        raise ReleaseUnavailable("no preexisting release archive cache")
    try:
        v = pinned_release(version, project_versions(slug))
        f = primary_file(v)
        name, digest = f["filename"], f["hashes"]["sha512"]
        if (not isinstance(name, str) or not name.endswith(".jar") or Path(name).name != name
                or "\\" in name or not _hex_digest(digest, 128)):
            raise ReleaseUnavailable("invalid pinned release file metadata")
    except (OSError, subprocess.CalledProcessError, ValueError, TypeError, KeyError, IndexError) as error:
        raise ReleaseUnavailable("release metadata unavailable") from error
    path = JARS / name
    if path.is_symlink():
        raise ReleaseUnavailable("release archive is not a regular cached file")
    if not path.exists():
        if cached_only:
            raise ReleaseUnavailable("pinned release archive not cached")
        # Preserve the explicit local measurement path, never reached by Pages.
        raw = get(f["url"])
        if hashlib.sha512(raw).hexdigest() != digest:
            raise ReleaseUnavailable("pinned release archive digest mismatch")
        JARS.mkdir(parents=True, exist_ok=True)
        path.write_bytes(raw)
    if not path.is_file():
        raise ReleaseUnavailable("release archive is not a regular cached file")
    # Read the exact verified stream rather than reopening the pathname after hashing.
    try:
        with path.open("rb") as stream:
            if hashlib.file_digest(stream, "sha512").hexdigest() != digest:
                raise ReleaseUnavailable("pinned release archive digest mismatch")
            stream.seek(0)
            yield stream, v["id"], digest
    except OSError as error:
        raise ReleaseUnavailable("cached release archive unreadable") from error


def _unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON catalog key: " + key)
        result[key] = value
    return result


def _catalog_path(root, relative):
    root = root.resolve()
    candidate = root / relative
    path = candidate.resolve()
    if path != candidate or not path.is_relative_to(root) or not path.is_file():
        raise ValueError("registry catalog is not a regular repository file")
    return path


def _reject_constant(value):
    raise ValueError("nonfinite JSON catalog value: " + value)


def _read_catalog_json(path, expected_sha=None):
    with path.open("rb") as stream:
        raw = stream.read(MAX_CATALOG_BYTES + 1)
    if len(raw) > MAX_CATALOG_BYTES:
        raise ValueError("registry catalog exceeds size bound")
    if expected_sha is not None and hashlib.sha256(raw).hexdigest() != expected_sha:
        raise ValueError("registry catalog digest mismatch")
    return json.loads(raw.decode("utf-8"), object_pairs_hook=_unique_object, parse_constant=_reject_constant)


def _hex_digest(value, length):
    return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{" + str(length) + "}", value) is not None


def _valid_provenance(source):
    if not isinstance(source, dict):
        return False
    if not isinstance(source.get("repository"), str) or not re.fullmatch(
            r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", source["repository"]):
        return False
    if not _hex_digest(source.get("revision"), 40):
        return False
    if source.get("kind") == "public-literal-registry-source":
        blobs = source.get("registry_blobs")
        return (set(source) == {"kind", "repository", "revision", "version_blob", "registry_blobs"}
                and _hex_digest(source.get("version_blob"), 40)
                and isinstance(blobs, dict) and set(blobs) == REGISTRY_KINDS
                and all(_hex_digest(value, 40) for value in blobs.values()))
    if source.get("kind") == "existing-release-catalog":
        return (set(source) == {"kind", "repository", "revision", "catalog_blob"}
                and _hex_digest(source.get("catalog_blob"), 40))
    return False


def _recipe_catalog_port(slug, ns):
    return ns in RECIPE_CATALOG_PROJECTS or slug in RECIPE_CATALOG_PROJECTS.values()


def _valid_recipe_provenance(source, slug, ns):
    """A reviewed project-owned receipt identifies the historical complete recipe tree."""
    if (not isinstance(source, dict)
            or set(source) != {"kind", "repository", "revision", "recipe_tree", "recipe_path",
                               "issue", "pull_request", "comments"}
            or source["kind"] != "project-owner-recipe-receipt"
            or source["repository"] != "devmogged/moddedMC-rust"
            or not _hex_digest(source["revision"], 40)
            or not _hex_digest(source["recipe_tree"], 40)
            or source["recipe_path"] != f"mods/{slug}/resources/data/{ns}/recipe"):
        return False
    comments = source["comments"]
    return (all(type(source[key]) is int and 0 < source[key] < 2**63 for key in ("issue", "pull_request"))
            and isinstance(comments, list) and 1 <= len(comments) <= 16
            and all(type(comment) is int and 0 < comment < 2**63 for comment in comments)
            and comments == sorted(set(comments)))


def _recipe_catalog_spec(spec, slug, pin, ns):
    if (RECIPE_CATALOG_PROJECTS.get(ns) != slug
            or not isinstance(spec, dict)
            or set(spec) != RECIPE_CATALOG_IDENTITY | {"basis", "file", "sha256"}
            or spec["basis"] != "recipe-files" or spec["namespace"] != ns or spec["slug"] != slug
            or not isinstance(spec["release"], str) or not 1 <= len(spec["release"]) <= 128
            or not isinstance(spec["release_id"], str) or not re.fullmatch(r"[A-Za-z0-9]{8}", spec["release_id"])
            or spec["file"] != f"scripts/registry-catalogs/{ns}-recipes-{spec['release_id']}.json"
            or not _hex_digest(spec["sha256"], 64)
            or not _hex_digest(spec["release_sha512"], 128)
            or not _valid_recipe_provenance(spec["source"], slug, ns)):
        raise ValueError("invalid recipe catalog identity or provenance: " + ns)
    if pin not in (spec["release"], spec["release_id"]):
        raise ValueError("recipe catalog release pin mismatch: " + ns)
    return spec


def catalog_spec(slug, pin, ns, *, root=Path(".")):
    """Select a catalog only for its reviewed namespace, project and release/build pin."""
    index = _read_catalog_json(_catalog_path(root, REGISTRY_INDEX))
    if (not isinstance(index, dict) or set(index) != {"version", "catalogs"}
            or type(index["version"]) is not int or index["version"] != 1
            or not isinstance(index["catalogs"], dict)):
        raise ValueError("invalid registry catalog index")
    if _recipe_catalog_port(slug, ns):
        return _recipe_catalog_spec(index["catalogs"].get(ns), slug, pin, ns)
    if ns not in index["catalogs"]:
        return None
    spec = index["catalogs"][ns]
    if (not isinstance(spec, dict)
            or set(spec) != {"namespace", "slug", "release", "release_id", "file", "sha256", "source"}
            or spec["namespace"] != ns or not re.fullmatch(r"[a-z0-9_.-]+", ns)
            or not isinstance(spec["slug"], str) or not re.fullmatch(r"[a-z0-9][a-z0-9_-]*", spec["slug"])
            or not isinstance(spec["release"], str) or not 1 <= len(spec["release"]) <= 128
            or not isinstance(spec["release_id"], str) or not re.fullmatch(r"[A-Za-z0-9]{8}", spec["release_id"])
            or not isinstance(spec["file"], str) or not re.fullmatch(
                r"(?:scripts/registry-catalogs|mods/[a-z0-9_-]+/catalog)/[a-z0-9_.-]+\.json", spec["file"])
            or not _hex_digest(spec["sha256"], 64) or not _valid_provenance(spec["source"])):
        raise ValueError("invalid registry catalog specification: " + ns)
    if spec["slug"] != slug:
        raise ValueError("registry catalog project mismatch: " + ns)
    if pin not in (spec["release"], spec["release_id"]):
        return None  # Never use a previous release's exact catalog for a new pin.
    return spec


def catalog_keys(spec, *, root=Path(".")):
    """Read a bounded factual ID map, verifying the declared digest before using it."""
    registrations = _read_catalog_json(_catalog_path(root, spec["file"]), spec["sha256"])
    if not isinstance(registrations, dict) or set(registrations) != REGISTRY_KINDS:
        raise ValueError("invalid registry catalog categories")
    keys = set()
    for kind, names in registrations.items():
        if not isinstance(names, list) or len(names) > MAX_CATALOG_IDS:
            raise ValueError("invalid registry catalog entries")
        for name in names:
            if (not isinstance(name, str) or not 1 <= len(name) <= 256
                    or not re.fullmatch(r"[a-z0-9_./-]+", name) or (kind, name) in keys):
                raise ValueError("invalid or repeated registry identifier")
            keys.add((kind, name))
    if not 1 <= len(keys) <= MAX_CATALOG_IDS:
        raise ValueError("empty or excessive registry catalog")
    return keys


def recipe_catalog_keys(spec, *, root=Path(".")):
    """Verify bounded receipt bytes, repeated source identity, and canonical full recipe IDs."""
    path = _catalog_path(root, spec["file"])
    if _inventory_path(path, directory=False, label="recipe catalog") is None:
        raise ValueError("recipe catalog is not a regular repository file")
    receipt = _read_catalog_json(path, spec["sha256"])
    if (not isinstance(receipt, dict) or set(receipt) != RECIPE_CATALOG_IDENTITY | {"recipe"}
            or not _valid_recipe_provenance(receipt["source"], spec["slug"], spec["namespace"])
            or any(receipt[key] != spec[key] for key in RECIPE_CATALOG_IDENTITY)):
        raise ValueError("recipe catalog receipt identity mismatch")
    names = receipt["recipe"]
    if (not isinstance(names, list) or not 1 <= len(names) <= MAX_CATALOG_IDS
            or any(not isinstance(name, str) or not 1 <= len(name) <= 256
                   or not re.fullmatch(r"[a-z0-9_.-]+(?:/[a-z0-9_.-]+)*", name)
                   or any(part in {".", ".."} for part in name.split("/")) for name in names)
            or names != sorted(set(names))):
        raise ValueError("invalid, repeated or unordered recipe identifier")
    return {("recipe", name) for name in names}


def release_content(slug, pin, ns, *, root=Path("."), cached_only=False):
    """Return IDs and their measurement basis; catalog ports never need an original JAR."""
    if _recipe_catalog_port(slug, ns):
        try:
            spec = catalog_spec(slug, pin, ns, root=root)
            keys = recipe_catalog_keys(spec, root=root)
        except (OSError, ValueError, RuntimeError) as error:
            return None, {"content_basis": "unavailable", "release_pin": pin, "content_reason": str(error)}
        return keys, {"content_basis": "recipe-files", "release_pin": pin,
                      "release_id": spec["release_id"], "release_sha512": spec["release_sha512"],
                      "catalog_sha256": spec["sha256"], "catalog_source": spec["source"]}
    spec = catalog_spec(slug, pin, ns, root=root)
    if spec is not None:
        return catalog_keys(spec, root=root), {
            "content_basis": "registry-catalog", "release_pin": pin, "release_id": spec["release_id"],
            "catalog_sha256": spec["sha256"], "catalog_source": spec["source"],
        }
    try:
        with jar_for(slug, pin, cached_only=cached_only) as (archive, release_id, digest):
            keys = original(archive, ns)
    except ReleaseUnavailable as error:
        return None, {"content_basis": "unavailable", "release_pin": pin, "content_reason": str(error)}
    except (OSError, ValueError, RuntimeError, zipfile.BadZipFile):
        return None, {"content_basis": "unavailable", "release_pin": pin,
                      "content_reason": "pinned release metadata could not be read"}
    basis = "recipe-files" if keys and all(kind == "recipe" for kind, _ in keys) else "language-label-estimate"
    return keys, {"content_basis": basis, "release_pin": pin, "release_id": release_id,
                  "release_sha512": digest}


def original(jar, ns):
    """Legacy local-JAR label/recipe estimate, not a registry declaration inventory."""
    z = zipfile.ZipFile(jar)
    keys = set()
    for n in z.namelist():
        if n == f"assets/{ns}/lang/en_us.json":
            labels = json.loads(z.read(n).decode("utf-8-sig"))
            if not isinstance(labels, dict):
                raise ValueError("language metadata must be an object")
            for k in labels:
                if m := re.fullmatch(rf"(block|item|entity)\.{ns}\.([a-z0-9_/]+)", k):
                    keys.add((m[1], m[2]))
    # The 10.18 item registry includes this hidden decoration without an English name.
    if ns == "magistuarmory":
        keys.add(("item", "cat_ears_decoration"))
    # Refined Storage builds color names from a shared translation at runtime.
    if ns == "refinedstorage":
        keys.update(("block", m[1]) for n in z.namelist()
                    if (m := re.fullmatch(r"assets/refinedstorage/blockstates/([a-z0-9_/]+)\.json", n)))
    if not keys:
        keys = {("recipe", m[1]) for n in z.namelist() if (m := re.fullmatch(rf"data/{ns}/recipes?/(.+)\.json", n))}
    return keys - NON_REGISTRY_TRANSLATIONS.get(ns, set())


def _linked_inventory_stat(info):
    return (stat.S_ISLNK(info.st_mode)
            or bool(getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT))


def _inventory_path(path, *, directory, label):
    """Validate a static local path from its ancestors before any source read."""
    absolute = path.absolute()
    if ".." in absolute.parts:
        raise ValueError(f"linked or indirect {label}: {path}")
    for candidate in (*reversed(absolute.parents), absolute):
        try:
            info = candidate.lstat()
        except FileNotFoundError:
            return None
        if _linked_inventory_stat(info):
            raise ValueError(f"linked or indirect {label}: {candidate}")
        if candidate != absolute or directory:
            if not stat.S_ISDIR(info.st_mode):
                raise ValueError(f"not a directory in {label}: {candidate}")
        elif not stat.S_ISREG(info.st_mode):
            raise ValueError(f"not a regular file in {label}: {candidate}")
    return path


def _inventory_files(directory, suffix, *, label, skip_unsafe_files=False):
    """Walk the owned tree without enumerating linked directories or reading special files."""
    if _inventory_path(directory, directory=True, label=label) is None:
        return
    stack = [directory]
    while stack:
        current = stack.pop()
        info = current.lstat()
        if _linked_inventory_stat(info) or not stat.S_ISDIR(info.st_mode):
            raise ValueError(f"linked or indirect {label}: {current}")
        with os.scandir(current) as entries:
            for entry in entries:
                info = entry.stat(follow_symlinks=False)
                selected = entry.name.endswith(suffix)
                if _linked_inventory_stat(info):
                    # A link is not a declaration or a subtree to inventory.
                    # Retain the existing recipe-file exclusion policy.
                    if selected and not skip_unsafe_files:
                        raise ValueError(f"linked or indirect {label}: {entry.path}")
                    continue
                if stat.S_ISDIR(info.st_mode):
                    stack.append(Path(entry.path))
                elif selected:
                    if stat.S_ISREG(info.st_mode):
                        yield Path(entry.path)
                    elif not skip_unsafe_files:
                        raise ValueError(f"not a regular file in {label}: {entry.path}")


def _generated_source(path):
    if _inventory_path(path, directory=False, label="source inventory") is None:
        raise FileNotFoundError(path)
    return path.read_text(encoding="utf-8")


def _recipe_names(root, namespace):
    """Match the archive's namespace and complete recipe-file tail."""
    if (not isinstance(namespace, str) or not re.fullmatch(r"[a-z0-9_.-]+", namespace)
            or namespace in {".", ".."}):
        raise ValueError("invalid recipe namespace")
    data = root / "resources/data" / namespace
    recipes = set()
    for folder in ("recipe", "recipes"):
        directory = data / folder
        for path in _inventory_files(directory, ".json", label="recipe inventory", skip_unsafe_files=True):
            recipes.add(path.relative_to(directory).as_posix()[:-5])
    return recipes


def _recycle_port(name, ns, crate):
    # A partly changed selector must become unavailable, not fall back to a
    # private count or misleading Modrinth slug.
    return name == RECYCLE_PORT[0] or ns == RECYCLE_PORT[3] or crate == RECYCLE_PORT[4]


def _recycle_identity(actual, expected):
    # Python's normal dict/list equality conflates integer, float and boolean
    # JSON identities. A rehashed receipt must still preserve their exact types.
    if type(actual) is not type(expected):
        return False
    if isinstance(expected, dict):
        return actual.keys() == expected.keys() and all(
            _recycle_identity(actual[key], value) for key, value in expected.items())
    if isinstance(expected, list):
        return len(actual) == len(expected) and all(
            _recycle_identity(a, b) for a, b in zip(actual, expected))
    return actual == expected


def _recycle_receipt(root):
    """Validate the fixed owner receipt and collect fully qualified recipe-file IDs."""
    path = _catalog_path(root, RECYCLE_RECEIPT)
    if _inventory_path(path, directory=False, label="manual recipe catalog") is None:
        raise ValueError("manual recipe catalog is not a regular repository file")
    receipt = _read_catalog_json(path, RECYCLE_RECEIPT_SHA256)
    observation = {"revision": RECYCLE_OBSERVED_REVISION, "recipe_roots": [
        {"namespace": ns, "recipe_tree": tree} for ns, tree in RECYCLE_ROOTS.items()]}
    if (not isinstance(receipt, dict) or set(receipt) != {
            "version", "kind", "crate", "release", "source", "current_tree_observation"}
            or type(receipt["version"]) is not int or receipt["version"] != 1
            or receipt["kind"] != "curseforge-project-owner-recipe-receipt"
            or receipt["crate"] != RECYCLE_PORT[4]
            or not _recycle_identity(receipt["release"], RECYCLE_RELEASE)
            or not _recycle_identity(receipt["current_tree_observation"], observation)):
        raise ValueError("Recycle Everything recipe receipt identity mismatch")
    source = receipt["source"]
    if (not isinstance(source, dict) or set(source) != set(RECYCLE_SOURCE) | {"recipe_roots"}
            or any(not _recycle_identity(source[key], value) for key, value in RECYCLE_SOURCE.items())
            or not isinstance(source["recipe_roots"], list)
            or len(source["recipe_roots"]) != len(RECYCLE_ROOTS)):
        raise ValueError("Recycle Everything recipe provenance mismatch")
    keys = set()
    for (ns, tree), category in zip(RECYCLE_ROOTS.items(), source["recipe_roots"]):
        if (not isinstance(category, dict)
                or set(category) != {"namespace", "recipe_path", "recipe_tree", "recipe_ids"}
                or category["namespace"] != ns or category["recipe_tree"] != tree
                or category["recipe_path"] != f"mods/{RECYCLE_PORT[4]}/resources/data/{ns}/recipe"):
            raise ValueError("Recycle Everything recipe root mismatch")
        ids = category["recipe_ids"]
        if (not isinstance(ids, list) or not 1 <= len(ids) <= MAX_CATALOG_IDS
                or any(not isinstance(name, str) or not 1 <= len(name) <= 256
                       or not re.fullmatch(rf"{ns}:[a-z0-9_.-]+(?:/[a-z0-9_.-]+)*", name)
                       or any(part in {".", ".."} for part in name.split(":", 1)[1].split("/"))
                       for name in ids)
                or ids != sorted(set(ids))):
            raise ValueError("invalid, repeated or unordered Recycle Everything recipe identifier")
        keys.update(("recipe", name) for name in ids)
        if len(keys) > MAX_CATALOG_IDS:
            raise ValueError("Recycle Everything recipe catalog exceeds id bound")
    return keys


def recycle_measurement(name, slug, pin, ns, crate, *, root=Path(".")):
    """Recompute a manual port's recipe-file coverage from its own current data only."""
    try:
        if (name, slug, pin, ns, crate) != RECYCLE_PORT:
            raise ValueError("invalid Recycle Everything manual selector")
        keys = _recycle_receipt(root)
        # The base Create crate can expose identical ids. Only files staged in
        # this add-on's own two namespaces may satisfy its receipt.
        actual = {f"{namespace}:{tail}" for namespace in RECYCLE_ROOTS
                  for tail in _recipe_names(root / "mods" / crate, namespace)}
        measured = coverage(keys, lambda kind, name: kind == "recipe" and name in actual)
    except (OSError, ValueError, RuntimeError) as error:
        return {"content_basis": "unavailable", "release_pin": RECYCLE_RELEASE["version"],
                "content_reason": str(error)}
    return {**measured, "content_basis": "recipe-files", "release_platform": "curseforge",
            "release_pin": RECYCLE_RELEASE["version"], "release_file_id": RECYCLE_RELEASE["file_id"],
            "tracked_release_sha1": RECYCLE_RELEASE["tracked_release_sha1"],
            "owner_local_sha512": RECYCLE_RELEASE["owner_local_sha512"],
            "catalog_sha256": RECYCLE_RECEIPT_SHA256, "catalog_source": {
                **RECYCLE_SOURCE, "kind": "curseforge-project-owner-recipe-receipt",
                "recipe_roots": [{"namespace": namespace, "recipe_tree": tree,
                                  "recipe_path": f"mods/{crate}/resources/data/{namespace}/recipe"}
                                 for namespace, tree in RECYCLE_ROOTS.items()]}}


def port_has(crate, mods=Path("mods"), *, namespace):
    """Whether the crate names an id in Rust or has that namespace's recipe file."""
    root = mods / crate
    sources = [p.read_text(encoding="utf-8", errors="ignore")
               for p in _inventory_files(root, ".rs", label="source inventory")]
    src = "\n".join(sources)
    recipes = _recipe_names(root, namespace)
    tokens = set(re.findall(r"[a-z0-9_]+", src))
    ids = set(re.findall(r'\bid:\s*"([a-z0-9_]+)"', src))  # catalog entries

    generated_blocks = set()
    generated_items = set()
    if crate == "create":
        # decor::register derives both partials from each registered palette slab.
        slabs = _generated_source(root / "src/decor_slab_data.rs")
        bases = re.findall(r'^\s*\("([a-z0-9_]+)_slab",', slabs, re.M)
        generated_blocks.update(f"{base}_{shape}" for base in bases for shape in ("stairs", "wall"))
    if crate == "railways":
        # palettes::register crosses these tuples and leaves the default color unprefixed.
        palette = _generated_source(root / "src/palettes.rs")
        colors = palette.split("const COLORS:", 1)[1].split("];", 1)[0]
        styles = palette.split("const STYLES:", 1)[1].split("];", 1)[0]
        boilers = _generated_source(root / "src/boilers.rs")
        boiler_styles = boilers.split("const BOILERS:", 1)[1].split("];", 1)[0]
        locometal_styles = re.findall(r'\(\s*"([a-z0-9_]+)"', styles + boiler_styles)
        for color, label in re.findall(r'\(\s*"([a-z0-9_]+)",\s*"([^"]*)"', colors):
            for style in locometal_styles:
                generated_blocks.add(f"{color}_{style}" if label else style)
        # The ordinary track loop registers both finished rails and their assembly intermediates.
        materials = _generated_source(root / "src/materials.rs")
        tracks = materials.split("const TRACKS:", 1)[1].split("];", 1)[0]
        for material in re.findall(r'\(\s*"([a-z0-9_]+)"', tracks):
            suffixes = ("_narrow", "_wide") if material == "create_andesite" else ("", "_narrow", "_wide")
            for suffix in suffixes:
                generated_blocks.add(f"track_{material}{suffix}")
                generated_items.add(f"track_incomplete_{material}{suffix}")
    if crate == "quark":
        # foliage::register constructs each sapling ID before passing it to register_pot.
        foliage = _generated_source(root / "src/foliage.rs")
        trees = foliage.split("const TREES:", 1)[1].split("];", 1)[0]
        names = re.findall(r'(?:path:\s*|blossom\()"([a-z_]+)"', trees)
        generated_blocks.update(f"potted_{name}_sapling" for name in names)
    # JSON catalogs the crate embeds with include_str!, such as {"id": "cataclysm:abyss_eye"}.
    embedded = {m.split(":")[-1] for p in _inventory_files(root / "src", ".json", label="embedded source inventory")
                for m in re.findall(r'"id"\s*:\s*"([a-z0-9_:]+)"', p.read_text(encoding="utf-8", errors="ignore"))}
    tokens |= embedded
    ids |= embedded
    # "smallships:{wood}_{kind}": fixed parts must match and every placeholder must be a word the port
    # uses. A format with no letters of its own ("{}_{}") only combines catalog entries.
    pats = set()
    for source in sources:
        constants = dict(re.findall(r'\bconst\s+([A-Z][A-Z0-9_]*)\s*:\s*&str\s*=\s*"([a-z0-9_:/]+)"', source))
        for lit in re.findall(r'"([a-z0-9_:]*\{[^"]*)"', source):
            lit = re.sub(r"\{([A-Z][A-Z0-9_]*)\}", lambda match: constants.get(match[1], match[0]), lit)
            parts = tuple(p for p in re.split(r"(\{[^}]*\})", lit.split(":")[-1]) if p)
            if all(p.startswith("{") or re.fullmatch(r"[a-z0-9_/]+", p) for p in parts) and any(not p.startswith("{") for p in parts):
                pats.add((parts, bool(re.search("[a-z]", re.sub(r"\{[^}]*\}", "", lit)))))

    def fits(name, parts, words):
        if not parts:
            return not name
        head, rest = parts[0], parts[1:]
        if not head.startswith("{"):
            return name.startswith(head) and fits(name[len(head):], rest, words)
        return any(name[:i] in words and fits(name[i:], rest, words) for i in range(1, len(name) + 1))

    def has(kind, name):
        if kind == "recipe":
            return name in recipes
        return ((kind == "block" and name in generated_blocks)
                or (kind == "item" and name in generated_items) or name in tokens
                or any(fits(name, p, tokens if own else ids) for p, own in pats))

    return has


def statuses():
    text = Path("docs/BACKLOG.md").read_text(encoding="utf-8")
    # The status cell is prose ("doing (#34)", "in progress"): anything not done or todo is doing.
    rows = {m[1].strip(): next((s for s in ("done", "todo") if m[2].strip().startswith(s)), "doing") for m in re.finditer(r"^\|([^|]+)\|[^|]+\|([^|]+)\|", text, re.M)}
    rows["Saints Dragons"] = re.search(r"^Saints Dragons \(.*?\): [^,]+, (\w+)", text, re.M)[1]
    return rows


def mechanics():
    """Ticked and total checklist boxes per port in docs/MECHANICS.md."""
    out, name = {}, None
    for line in Path("docs/MECHANICS.md").read_text(encoding="utf-8").splitlines():
        if line.startswith("## "):
            name = line[3:].strip()
            out[name] = {"done": 0, "total": 0}
        elif name and (m := re.match(r"- \[([ xX])\]", line)):
            out[name]["total"] += 1
            out[name]["done"] += m[1] != " "
    return out


def coverage(keys, has):
    """Counts per kind and the ids the port is still missing."""
    kinds, missing = {}, []
    for kind, name in sorted(keys):
        k = kinds.setdefault(kind, [0, 0])
        k[1] += 1
        if has(kind, name):
            k[0] += 1
        else:
            missing.append([kind, name])
    return {"done": sum(k[0] for k in kinds.values()), "total": len(keys), "kinds": kinds, "missing": missing}


def measure_private(*, cached_only=False):
    """Measures the private ports from their branches and writes PRIVATE_FILE."""
    by_name = {p[0]: p for p in PORTS}
    result = {}
    for name, (crate, branch) in PRIVATE.items():
        _, slug, version, ns, _ = by_name[name]
        commit = subprocess.run(["git", "rev-parse", "--short=10", branch], capture_output=True, text=True, check=True).stdout.strip()
        archive = subprocess.run(["git", "archive", branch, f"mods/{crate}"], capture_output=True, check=True).stdout
        with TemporaryDirectory() as directory:
            with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
                tar.extractall(directory, filter="data")
            keys, basis = release_content(slug, version, ns, cached_only=cached_only)
            if keys is None:
                raise ReleaseUnavailable(f"{name}: {basis['content_reason']}")
            measured = coverage(keys, port_has(crate, Path(directory, "mods"), namespace=ns)) | basis
        result[name] = {"branch": branch, "commit": commit, "measured": datetime.date.today().isoformat(), **measured}
    PRIVATE_FILE.write_text(json.dumps(result, indent=1) + "\n", encoding="utf-8")
    for name, c in result.items():
        print(f"{name:30} {c['done']}/{c['total']} from {c['branch']} {c['commit']}")


def scenario_counts():
    """Bot and client scenario files per port, matched by crate or mod id in the file name (longest match wins)."""
    norm = lambda s: re.sub(r"[^a-z0-9]", "", s.lower())
    aliases = {}
    for name, _, _, ns, crate in PORTS:
        for a in {ns, crate or "", (crate or "").removeprefix("create-"), ns.removeprefix("create_")} - {""}:
            if len(norm(a)) >= 4:
                aliases.setdefault(norm(a), set()).add(name)
    counts = {}
    for kind, root in (("bot", Path("tests/scenarios")), ("client", Path("tests/client"))):
        for path in root.rglob("*.txt") if root.exists() else []:
            stem = norm(path.relative_to(root).as_posix().removesuffix(".txt"))
            hits = [a for a in aliases if a in stem]
            if hits:
                best = max(map(len, hits))
                for a in hits:
                    if len(a) == best:
                        for name in aliases[a]:
                            counts.setdefault(name, {"bot": 0, "client": 0})[kind] += 1
    return counts


def private_measurement(record, slug, pin, ns):
    """A historical private count cannot become exact just because a new catalog appeared."""
    measured = dict(record)
    measured.pop("registry_catalog_available", None)
    done, total = measured.get("done"), measured.get("total")
    if (done is not None or total is not None) and (
            type(done) is not int or type(total) is not int or not 0 <= done <= total):
        raise ValueError("invalid private content counts")
    spec = catalog_spec(slug, pin, ns)
    keys = catalog_keys(spec) if spec is not None else None  # Validate the available/current receipt.
    basis = measured.get("content_basis")
    if basis == "registry-catalog":
        if (spec is None or measured.get("release_id") != spec["release_id"]
                or measured.get("catalog_sha256") != spec["sha256"]
                or measured.get("catalog_source") != spec["source"] or total != len(keys)):
            measured["content_basis"] = "historical-registry-catalog"
    elif basis == "recipe-files" and (measured.get("release_pin") != pin
            or not _hex_digest(measured.get("release_sha512"), 128)
            or not isinstance(measured.get("release_id"), str)):
        measured["content_basis"] = "historical-recipe-files"
    elif basis not in ("recipe-files", "historical-recipe-files", "historical-registry-catalog"):
        if basis != "language-label-estimate" or measured.get("release_pin") != pin:
            measured["content_basis"] = "historical-label-estimate"
    if spec is not None and measured["content_basis"] != "registry-catalog":
        measured["registry_catalog_available"] = True
    return measured


def measured_complete(port):
    """Do not automatically mark a port done from a language-label estimate."""
    done, total = port.get("done"), port.get("total")
    return (port.get("content_basis") in {"registry-catalog", "recipe-files"}
            and type(done) is int and type(total) is int and total > 0 and done == total)


def measure(*, cached_only=False):
    status = statuses()
    private = json.loads(PRIVATE_FILE.read_text(encoding="utf-8")) if PRIVATE_FILE.exists() else {}
    scenarios = scenario_counts()
    checklist = mechanics()
    out = []
    for name, slug, version, ns, crate in PORTS:
        st = status[name]
        assert st in ("done", "doing", "todo"), (name, st)
        port = {"name": name, "state": st, "slug": slug, "version": version, "crate": crate,
                "scenarios": scenarios.get(name, {"bot": 0, "client": 0})}
        if _recycle_port(name, ns, crate):
            port |= recycle_measurement(name, slug, version, ns, crate)
        elif name in private and not _recipe_catalog_port(slug, ns):
            port |= {"private": True, **private_measurement(private[name], slug, version, ns)}
        elif slug:
            keys, basis = release_content(slug, version, ns, cached_only=cached_only)
            port |= basis
            if keys is not None:
                port |= coverage(keys, port_has(crate, namespace=ns) if crate else (lambda *_: False))
        port["mechanics"] = checklist[name]  # KeyError: add the port to docs/MECHANICS.md
        m = port["mechanics"]
        # Recycle retains the recorded BACKLOG status: recipe-file completeness
        # cannot settle the separately registered material items or gameplay.
        if (not _recycle_port(name, ns, crate) and m["total"]
                and m["done"] == m["total"] and measured_complete(port)):
            port["state"] = "done"
        out.append(port)
    missing = {p.name for p in Path("mods").iterdir() if p.is_dir()} - {p[4] for p in PORTS} - {"counter", "wayshrine", "create-dragons-plus"}
    assert not missing, f"add these crates to PORTS: {missing}"
    return out


COLORS = {"done": "#2f9e44", "doing": "#e8890c", "todo": "#868e96"}
ROW, NAME_W, BAR_W, GAP, W = 26, 230, 200, 20, 1060


def pct(p):
    return p["done"] / p["total"] if p.get("total") else 0.0  # unmeasured is never a full content bar


def mpct(p):
    m = p["mechanics"]
    return m["done"] / m["total"] if m["total"] else 0.0


def svg(ports):
    ports = sorted(ports, key=lambda p: (-mpct(p), -pct(p), p["name"]))
    h = 60 + ROW * len(ports) + 40
    mx = NAME_W + BAR_W + GAP
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {h}" font-family="system-ui, -apple-system, Segoe UI, sans-serif">',
           "<style>text{fill:#1f2328}.dim{fill:#59636e}.track{fill:#eaeef2}"
           "@media (prefers-color-scheme: dark){text{fill:#e6edf3}.dim{fill:#9198a1}.track{fill:#262c36}}</style>",
           f'<text x="0" y="20" font-size="15" font-weight="600">How much of each original mod its port has</text>'
           f'<text class="dim" x="{NAME_W}" y="48" font-size="12">Content matches (see basis)</text>'
           f'<text class="dim" x="{mx}" y="48" font-size="12">Mechanics (docs/MECHANICS.md)</text>'
           f'<text class="dim" x="{W}" y="20" font-size="12" text-anchor="end">updated {datetime.datetime.now(datetime.UTC):%Y-%m-%d %H:%M} UTC</text>']
    for i, p in enumerate(ports):
        name, st, done, total = p["name"], p["state"], p.get("done"), p.get("total")
        unit = {"registry-catalog": " registry IDs", "recipe-files": " recipes",
                "language-label-estimate": " est. labels", "historical-label-estimate": " historical labels",
                "historical-registry-catalog": " historical IDs",
                "historical-recipe-files": " historical recipes"}.get(p.get("content_basis"), " estimated")
        y = 60 + i * ROW
        f, mf, m = pct(p), mpct(p), p["mechanics"]
        label = {"done": "done", "doing": "in progress", "todo": "not started"}[st]
        if done is None:
            note = "content unavailable" if p.get("content_basis") == "unavailable" else "content not measured"
        elif total == 0:
            note = "no content to count"
        else:
            note = f"{done:,} of {total:,}{unit}"
        note = f"{note} · {m['done']} of {m['total']} mechanics · {label}"
        tests = sum(p.get("scenarios", {}).values())
        if tests:
            note += f" · {tests:,} test{'s' * (tests != 1)}"
        out.append(f'<text x="{NAME_W - 10}" y="{y + 15}" font-size="13" text-anchor="end">{escape(name)}</text>'
                   f'<rect class="track" x="{NAME_W}" y="{y + 4}" width="{BAR_W}" height="14" rx="3"/>'
                   + (f'<rect x="{NAME_W}" y="{y + 4}" width="{BAR_W * f:.1f}" height="14" rx="3" fill="{COLORS[st]}"/>' if f else "")
                   + f'<rect class="track" x="{mx}" y="{y + 4}" width="{BAR_W}" height="14" rx="3"/>'
                   + (f'<rect x="{mx}" y="{y + 4}" width="{BAR_W * mf:.1f}" height="14" rx="3" fill="{COLORS[st]}"/>' if mf else "")
                   + f'<text class="dim" x="{mx + BAR_W + 10}" y="{y + 15}" font-size="12">{escape(note)}</text>')
    y = h - 18
    for i, (st, label) in enumerate([("done", "Done"), ("doing", "In progress"), ("todo", "Not started")]):
        out.append(f'<rect x="{NAME_W + i * 120}" y="{y - 11}" width="12" height="12" rx="2" fill="{COLORS[st]}"/>'
                   f'<text class="dim" x="{NAME_W + i * 120 + 18}" y="{y}" font-size="12">{label}</text>')
    out.append("</svg>")
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    args = sys.argv[1:]
    if "--check-releases" in args:
        args.remove("--check-releases")
        sys.exit(check_releases(args))
    cached_only = "--cached-only" in args
    if cached_only:
        args.remove("--cached-only")
    if "--private" in args:
        measure_private(cached_only=cached_only)
        sys.exit()
    js = None
    if "--js" in args:
        i = args.index("--js")
        js = Path(args[i + 1])
        del args[i:i + 2]
    ports = measure(cached_only=cached_only)
    out = Path(args[0] if args else "target/progress.svg")
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(svg(ports), encoding="utf-8")
    if js:
        js.write_text(f"window.COVERAGE = {json.dumps({'generated': datetime.datetime.now(datetime.UTC).isoformat(timespec='seconds'), 'ports': ports}, separators=(',', ':'))};\n", encoding="utf-8")
    for p in sorted(ports, key=lambda p: -pct(p)):
        print(f"{p['name']:30} {p['state']:6} {p.get('done')}/{p.get('total')} "
              f"({p.get('content_basis', 'unmeasured')})  mechanics {p['mechanics']['done']}/{p['mechanics']['total']}")
