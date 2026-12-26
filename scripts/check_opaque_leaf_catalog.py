"""Verify the actual host-generated pack for the isolated reserved-leaf fixture."""
import argparse
import hashlib
import io
import json
import pathlib
import re
import zipfile

CATALOG = "assets/moddedmc/moddedmc/opaque_leaf_carriers.json"
STONE = "minecraft:block/stone"
DIRT = "minecraft:block/dirt"
LIMIT = 1 << 20
SERVER_INFO = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
SERVER_OFFER = re.compile(SERVER_INFO + r"moddedmc: serving resource pack on port ([0-9]+) \(SHA-1 ([0-9a-f]{40})\)")
SERVER_OFFER_PREFIX = re.compile(SERVER_INFO + r"moddedmc: serving resource pack on port")
SERVER_READY = re.compile(SERVER_INFO + r"Started server; took(?:\s|$)")
NORMAL_STOP = "[scenario] normal-stop exit-code="


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key {key!r}")
        result[key] = value
    return result


def decode(data):
    if len(data) > LIMIT:
        raise ValueError("oversize fixture metadata")
    return json.loads(data.decode("utf-8"), object_pairs_hook=unique_object)


def read_member(archive, name):
    matches = [entry for entry in archive.infolist() if entry.filename == name]
    if len(matches) != 1:
        raise ValueError(f"missing or duplicate ZIP member {name}")
    member = matches[0]
    if member.orig_filename != name or member.is_dir() or member.file_size > LIMIT:
        raise ValueError(f"invalid ZIP member {name}")
    with archive.open(member) as source:
        return decode(source.read(LIMIT + 1))


def valid_id(value):
    return type(value) is int and 0 <= value <= 65535


def verify(archive, assignments):
    if set(assignments) != {STONE + "|0|0", DIRT + "|0|0"}:
        raise ValueError("not the isolated two-look registration")
    opaque, conflict = [assignments[model + "|0|0"] for model in (STONE, DIRT)]
    if not valid_id(opaque) or not valid_id(conflict) or opaque == conflict:
        raise ValueError("invalid or shared distinct-look wires")
    catalog = read_member(archive, CATALOG)
    if not isinstance(catalog, list) or not all(valid_id(value) for value in catalog):
        raise ValueError("malformed opaque leaf catalog")
    if catalog != [opaque]:
        raise ValueError("catalog did not admit only the unanimous wire")

    found = {STONE: [], DIRT: []}
    names = sorted(
        name
        for name in archive.namelist()
        if re.fullmatch(r"assets/minecraft/blockstates/[a-z_]+_leaves\.json", name)
    )
    if not names or len(names) > 64:
        raise ValueError("unexpected stock leaf variant files")
    for name in names:
        family = pathlib.PurePosixPath(name).stem
        stock = "minecraft:block/" + family
        document = read_member(archive, name)
        has_replacement = has_wet = False
        for variant, model in document["variants"].items():
            props = dict(pair.split("=", 1) for pair in variant.split(","))
            distance, wet = int(props["distance"]), props["waterlogged"]
            declared = model["model"]
            if declared != stock and declared not in found:
                raise ValueError(f"unexpected third leaf model: {name} {variant}")
            if distance == 7 or wet == "true":
                if declared != stock:
                    raise ValueError(f"ordinary/wet leaf model was changed: {name} {variant}")
                has_replacement |= distance == 7 and wet == "false"
                has_wet |= wet == "true"
            if declared in found:
                if not (1 <= distance <= 6 and wet == "false"):
                    raise ValueError(f"unexpected reserved wire: {name} {variant}")
                found[declared].append({"block": "minecraft:" + family, "variant": variant})
        if not has_replacement or not has_wet:
            raise ValueError(f"missing ordinary or wet controls in {name}")
    if any(len(wires) != 1 for wires in found.values()):
        raise ValueError("expected one reserved dry leaf variant per look")
    return {
        "opaque": {"wire_id": opaque, **found[STONE][0]},
        "conflict": {"wire_id": conflict, **found[DIRT][0]},
    }


def verify_boot_offers(server, sha1):
    # scenario.ps1 stamps normal-stop only after the owned server exits.
    # Each fresh or cold boot must offer its own pack before native readiness.
    completed = 0
    offered = ready = False
    for line in server.removeprefix("\ufeff").splitlines():
        if SERVER_OFFER_PREFIX.match(line):
            offer = SERVER_OFFER.fullmatch(line)
            if (offer is None or offer[2] != sha1 or completed >= 2
                    or offered or ready):
                raise ValueError("unexpected or mismatched opaque leaf pack offer")
            offered = True
        elif SERVER_READY.match(line):
            if completed >= 2 or not offered or ready:
                raise ValueError("native readiness without exactly one pack offer")
            ready = True
        elif line.startswith(NORMAL_STOP):
            if line != NORMAL_STOP + "0" or completed >= 2 or not ready or not offered:
                raise ValueError("opaque leaf boot lacked a successful normal stop")
            completed += 1
            offered = ready = False
    if completed != 2 or offered or ready:
        raise ValueError("expected two complete native pack offer/ready/stop epochs")
    return completed


def proof(run):
    # Only the fresh fixture-owned run is inspected. No ZIP extraction or media reads.
    files = list(run.glob("*/moddedmc/carriers.json"))
    archives = list((run / "cache" / "moddedmc").glob("resource-pack-*.zip"))
    if len(files) != 1 or len(archives) != 1:
        raise ValueError("expected exactly one fixture registry and generated pack")
    assignments = decode(files[0].read_bytes())
    path = archives[0]
    if path.stat().st_size > 128 << 20:
        raise ValueError("unexpected fixture pack size")
    with path.open("rb") as source:
        sha1 = hashlib.file_digest(source, "sha1").hexdigest()
    if path.name != f"resource-pack-{sha1}.zip":
        raise ValueError("generated pack filename disagrees with its bytes")
    log = run / "scenario.log"
    if not log.is_file() or log.stat().st_size > 16 << 20:
        raise ValueError("missing or oversized runner log")
    server = log.read_text(encoding="utf-8", errors="replace")
    advertised = verify_boot_offers(server, sha1)
    with zipfile.ZipFile(path) as archive:
        result = verify(archive, assignments)
    with path.open("rb") as source:
        result["pack_sha256"] = hashlib.file_digest(source, "sha256").hexdigest()
    result["pack_sha1"] = sha1
    result["server_advertisements"] = advertised
    print(json.dumps(result, sort_keys=True))


def self_test():
    variants = {
        "distance=1,persistent=false,waterlogged=false": {"model": STONE},
        "distance=2,persistent=false,waterlogged=false": {"model": DIRT},
        "distance=7,persistent=false,waterlogged=false": {"model": "minecraft:block/oak_leaves"},
        "distance=1,persistent=false,waterlogged=true": {"model": "minecraft:block/oak_leaves"},
    }
    assignments = {STONE + "|0|0": 42, DIRT + "|0|0": 43}

    def check(catalog, rows, ids):
        with io.BytesIO() as buffer:
            with zipfile.ZipFile(buffer, "w") as archive:
                archive.writestr(CATALOG, json.dumps(catalog))
                archive.writestr(
                    "assets/minecraft/blockstates/oak_leaves.json",
                    json.dumps({"variants": rows}),
                )
            with zipfile.ZipFile(buffer) as archive:
                return verify(archive, ids)

    result = check([42], variants, assignments)
    assert result["opaque"]["wire_id"] == 42 and result["conflict"]["wire_id"] == 43
    wet = dict(variants)
    wet["distance=1,persistent=false,waterlogged=true"] = {"model": DIRT}
    third = dict(variants)
    third["distance=3,persistent=false,waterlogged=false"] = {"model": "minecraft:block/sand"}
    for catalog, rows, ids in [
        ([42, 43], variants, assignments),
        ([42, 42], variants, assignments),
        ([], variants, assignments),
        ([True], variants, assignments),
        ([42], wet, assignments),
        ([42], third, assignments),
        ([42], variants, {STONE + "|0|0": 42, DIRT + "|0|0": 42}),
    ]:
        try:
            check(catalog, rows, ids)
        except ValueError:
            continue
        raise AssertionError("invalid fixture receipt was admitted")
    print("opaque leaf catalog verifier: one valid and seven refusal cases")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=pathlib.Path, nargs="?")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test and args.run is None:
        self_test()
    elif args.run is not None and not args.self_test:
        proof(args.run)
    else:
        parser.error("provide a fixture run directory or --self-test")


if __name__ == "__main__":
    main()
