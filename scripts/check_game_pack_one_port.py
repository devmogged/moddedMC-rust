"""Validate an owned, completed one-port stock-client receipt, without running it."""

import argparse
import hashlib
import json
import re
import uuid
from pathlib import Path

from check_prebuilt_stock_smoke import (
    MAX_LOG, MAX_MANIFEST, HEX64, SERVER_INFO, SERVER_MODS, SERVER_PACK,
    SERVER_READY, hex_value, normalized, owned_file, parse_json, read_owned, require,
    require_clean_native_stop, require_scene_blob, steps_from, verify_epochs,
)

SCENE = Path(__file__).resolve().parents[1] / "tests/client/game-pack-one-port.txt"
# Exact tracked one-port source; do not allow a different matching report scene.
SCENE_BLOB = "178e048de989e961af205268934d3d2f17c7198c"
DEAD_URL = "http://127.0.0.1:1/unreachable-pack.zip"
# The pinned native initial configuration offer uses UUID v3(DNS, exact URL).
DEAD_PACK_ID = str(uuid.uuid3(uuid.NAMESPACE_DNS, DEAD_URL))
ARTIFACTS = {"server/console.log", "client/game/logs/latest.log", "launcher.log"}
FRAME, CHUNK, SLICE = 12, 64 * 1024, 4 * 1024 * 1024
MAX_ASSET, MAX_PACK = 8 * 1024 * 1024, 256 * 1024 * 1024
MAX_ARCHIVE, MAX_PAYLOAD, MAX_REQUESTS = 64 * 1024 * 1024, 284 * 1024 * 1024, 120001
# The isolated scenario writes color=false, default target/thread flags off,
# and forces RUST_LOG=debug. These are native DEBUG fields, not the rolling
# file logger (which drops structured fields) or text echoed by a client.
COUNTER = re.compile(
    r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+)?DEBUG\s+"
    r"Configuration game pack loaded connection=([0-9]{1,20}) "
    r"requests=([0-9]{1,6}) payload_bytes=([0-9]{1,10})"
)
JOIN = re.compile(SERVER_INFO + r"TestClient joined the game")
LEFT = re.compile(SERVER_INFO + r"TestClient left the game")
COUNTER_MOD = re.compile(SERVER_INFO + r"moddedmc: loaded counter \S+ from (?:.*[/\\])?counter\.mmc")


def verify_report(report, scenario, run_name):
    require_scene_blob(scenario, SCENE_BLOB)
    require(isinstance(report, dict) and report.get("status") == "PASS"
            and report.get("error", "missing") is None, "Not a complete PASS report")
    name, directory = report.get("scenario"), report.get("directory")
    name = name.replace("\\", "/") if isinstance(name, str) else ""
    require((name == "tests/client/game-pack-one-port.txt"
             or name.endswith("/tests/client/game-pack-one-port.txt"))
            and isinstance(directory, str)
            and directory.replace("\\", "/").rstrip("/").split("/")[-1] == run_name,
            "Not the owned normal one-port scene")
    listed = report.get("artifacts")
    require(isinstance(listed, list) and all(isinstance(p, str) for p in listed),
            "Missing report artifacts")
    paths = [p.replace("\\", "/") for p in listed]
    require(len(paths) == len(set(paths)) and ARTIFACTS <= set(paths)
            and {p for p in paths if re.fullmatch(r"server/console(?:-[1-9][0-9]*)?\.log", p)}
            == {"server/console.log"}, "Expected one retained server boot")
    require(sum(line.strip() == "one-tunnel-pack" for line in scenario.splitlines()) == 1,
            "Missing exact refused HTTP harness directive")
    rows, expected = report.get("steps"), steps_from(scenario)
    require(isinstance(rows, list) and len(rows) == len(expected), "Incomplete exact one-port steps")
    states, packs, messages = [], [], []
    for row, (line, step) in zip(rows, expected):
        require(isinstance(row, dict) and type(row.get("line")) is int and row["line"] == line
                and row.get("step") == step and row.get("status") == "PASS"
                and row.get("detail", "missing") is None, f"Wrong one-port receipt at line {line}")
        result = row.get("result")
        if step == "client disconnect" or step.startswith(("client join ", "client reconnect ")):
            connected = step != "client disconnect"
            require(isinstance(result, dict) and result.get("connected") is connected
                    and result.get("username") == "TestClient"
                    and result.get("native_window_unfocused") is True
                    and result.get("dimension", "missing") == ("minecraft:overworld" if connected else None)
                    and type(result.get("client_tick")) is int and result["client_tick"] >= 0,
                    "Missing actual isolated same-client connection state")
            states.append(result["client_tick"])
        elif step.startswith("client wait_resource_pack "):
            require(isinstance(result, dict) and result.get("loaded") is True
                    and result.get("reload_completed") is True
                    and result.get("fixture_dead_http_offer") is True
                    and result.get("pack_ids") == [DEAD_PACK_ID],
                    "Missing loaded/reloaded exact deliberately unavailable HTTP offer")
            packs.append(DEAD_PACK_ID)
        elif step == "client wait_chunks":
            require(isinstance(result, dict) and result.get("ready") is True,
                    "Missing real terrain readiness")
        elif step.startswith("client assert_chat "):
            label = json.loads(step.removeprefix("client assert_chat "))["text"]
            require(isinstance(result, dict) and result.get("message") == label,
                    "Missing actual translated one-port content witness")
            messages.append(label)
        elif step == "client assert_no_render_errors":
            require(isinstance(result, dict) and result.get("errors") == [],
                    "Missing actual clean renderer/reload diagnostic result")
        elif step.startswith("client wait_ticks "):
            count = json.loads(step.removeprefix("client wait_ticks "))["ticks"]
            require(isinstance(result, dict) and type(result.get("elapsed_ticks")) is int
                    and result["elapsed_ticks"] == count, "Missing actual client tick wait")
        elif step == "expect TestClient left the game":
            receipt = normalized(result["line"]) if isinstance(result, dict) and isinstance(result.get("line"), str) else []
            require(len(receipt) == 1 and LEFT.fullmatch(receipt[0]),
                    "No actual matching server disconnect message")
    require(len(states) == 3 and states[0] < states[1] < states[2] and len(packs) == 2
            and messages == ["Cold witness: One Port A", "Warm witness: One Port A"],
            "Incomplete distinct two-join cold/warm scene")
    return states


def verify_log(server):
    require_clean_native_stop(server)
    lines = normalized(server)
    ready = [i for i, line in enumerate(lines) if SERVER_READY.match(line)]
    offer = [(i, int(m[1]), m[2]) for i, line in enumerate(lines) if (m := SERVER_PACK.fullmatch(line))]
    mods = [(i, int(m[1])) for i, line in enumerate(lines) if (m := SERVER_MODS.fullmatch(line))]
    counter_mod = [i for i, line in enumerate(lines) if COUNTER_MOD.fullmatch(line)]
    require(len(ready) == len(offer) == len(mods) == len(counter_mod) == 1 and mods[0][1] == 1
            and 1 < offer[0][1] <= 65535
            and max(offer[0][0], mods[0][0], counter_mod[0]) < ready[0],
            "Expected exactly one actual counter/pack/native boot")
    counter = [(i, tuple(map(int, m.groups()))) for i, line in enumerate(lines)
               if (m := COUNTER.fullmatch(line))]
    joins = [i for i, line in enumerate(lines) if JOIN.fullmatch(line)]
    left = [i for i, line in enumerate(lines) if LEFT.fullmatch(line)]
    require(len(counter) == len(joins) == 2 and left
            and ready[0] < counter[0][0] < joins[0] < left[0] < counter[1][0] < joins[1]
            and sum(joins[0] < i < counter[1][0] for i in left) == 1
            and len(left) <= 2 and (len(left) == 1 or left[1] > joins[1]),
            "Missing actual ordered two-connection game-pack counter/leave/join receipts")
    # Other players are not part of this single-client local fixture. Extra
    # malformed/duplicate pack counter lines cannot be silently ignored.
    require(sum("Configuration game pack loaded" in line for line in lines) == 2
            and sum(re.fullmatch(SERVER_INFO + r".+ joined the game", line) is not None
                    for line in lines) == 2,
            "Ambiguous counter or participant history")
    cold, warm = counter[0][1], counter[1][1]
    require(cold[0] != warm[0] and all(0 <= entry[0] < 2**64 for entry in (cold, warm))
            and 0 < cold[1] <= MAX_REQUESTS and 0 < cold[2] <= MAX_PAYLOAD
            and warm[1:] == (0, 0), "Not distinct positive cold and zero-request/byte warm connections")
    return offer[0][2], cold, warm


def verify_game_epochs(client):
    digest, epochs = verify_epochs(client)
    require(all(e["transport"] == "game" for e in epochs)
            and epochs[0]["flags"] == epochs[1]["flags"],
            "Both actual epochs must use the same hashed game protocol")
    return digest, epochs


def metadata_hash(value, width):
    require(isinstance(value, list) and len(value) == width
            and all(type(byte) is int and 0 <= byte <= 255 for byte in value), "Invalid ZIP index digest")
    return bytes(value).hex()


def object_payload(size):
    # Includes 12-byte configuration frame headers, even for an empty asset.
    return size + FRAME * max(1, (size + CHUNK - 1) // CHUNK)


def verify_manifest(manifest_bytes, manifest_digest, archive, zip_sha1, zip_size, flags, cold):
    require(hashlib.sha256(manifest_bytes).hexdigest() == manifest_digest,
            "Actual manifest metadata hash differs from client verification")
    manifest = parse_json(manifest_bytes)
    require(isinstance(manifest, dict), "Invalid manifest")
    version = hex_value(manifest.get("pack_version"), HEX64, "pack_version")
    require(isinstance(archive, dict) and metadata_hash(archive.get("sha1"), 20) == zip_sha1
            and metadata_hash(archive.get("sha256"), 32) == version
            and type(archive.get("size")) is int and archive["size"] == zip_size
            and 0 < zip_size <= MAX_PAYLOAD, "Offered ZIP metadata/retained file size mismatch")
    require(not flags & 0x100000 or zip_size <= MAX_ARCHIVE,
            "Negotiated hashed archive slice limit contradicts ZIP metadata")
    assets = manifest.get("assets")
    require(isinstance(assets, list) and 0 < len(assets) <= 120000, "Invalid manifest catalog")
    paths, sizes, total = set(), {}, 0
    for entry in assets:
        require(isinstance(entry, dict), "Invalid manifest asset")
        path, size = entry.get("path"), entry.get("size")
        digest = hex_value(entry.get("sha256"), HEX64, "asset SHA-256")
        require(isinstance(path, str) and (path == "pack.mcmeta" or (path.startswith("assets/")
                    and len(path) <= 512 and all(re.fullmatch(r"[a-z0-9_.-]+", part)
                    and part not in (".", "..") for part in path.split("/"))))
                and path not in paths and type(size) is int and 0 <= size <= MAX_ASSET,
                "Invalid or duplicate catalog entry")
        require(digest not in sizes or sizes[digest] == size, "Conflicting sizes for a shared digest")
        sizes[digest] = size
        paths.add(path)
        total += size
    require({"pack.mcmeta", "assets/demo/lang/en_us.json"} <= paths and total <= MAX_PACK,
            "Missing counter translation or oversized catalog")
    # Exact fresh no-retry totals for the matching merged Companion. Small
    # catalogs request each unique object; the opt-in *hashed* archive-slice
    # optimization uses fixed slices only for entirely cold eligible sets.
    mode = "objects"
    objects = list(sizes.values())
    if flags & 0x100000 and len(sizes) >= 1024 and zip_size <= MAX_ARCHIVE and zip_size <= 2 * sum(objects):
        mode = "hashed-archive-slices"
        objects = [min(SLICE, zip_size - i) for i in range(0, zip_size, SLICE)]
    expected_sizes = [len(manifest_bytes), *objects]
    requests = len(expected_sizes)
    payload = sum(map(object_payload, expected_sizes))
    require(cold[1:] == (requests, payload),
            f"Cold transfer counters differ from complete fresh {mode}: expected {requests}/{payload}")
    return {"catalog_paths": len(paths), "unique_asset_digests": len(sizes),
            "manifest_bytes": len(manifest_bytes), "manifest_sha256": manifest_digest,
            "pack_version": version, "server_zip_sha1": zip_sha1, "server_zip_bytes": zip_size,
            "cold_mode": mode, "expected_cold_requests": requests, "expected_cold_payload_bytes": payload}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, help="Original retained owned game-pack-one-port run")
    args = parser.parse_args()
    try:
        root = args.run.absolute()
        def get(path, limit=MAX_LOG):
            return read_owned(root, path, limit)
        states = verify_report(parse_json(get("report.json", 4 * 1024 * 1024)),
                               SCENE.read_text(encoding="utf-8"), root.name)
        digest, epochs = verify_game_epochs(get("client/game/logs/latest.log").decode("utf-8-sig"))
        zip_sha1, cold, warm = verify_log(get("server/console.log").decode("utf-8-sig"))
        cache = "server/cache/moddedmc"
        manifest = get(f"{cache}/resource-pack-manifest-{digest}.json", MAX_MANIFEST)
        archive = parse_json(get(f"{cache}/resource-pack-index.json", 2048))
        # Stat the exact retained server ZIP only. Never open/archive/decode media.
        zip_size = owned_file(root, f"{cache}/resource-pack-{zip_sha1}.zip", MAX_PAYLOAD).stat().st_size
        proof = verify_manifest(manifest, digest, archive, zip_sha1, zip_size, epochs[0]["flags"], cold)
        print(json.dumps({"scope": "retained isolated one-port hashed game cold/warm receipts",
                          "client_ticks": states, "fixture_dead_http_offer": True,
                          "pack_id": DEAD_PACK_ID, "epochs": epochs,
                          "cold": dict(zip(("connection", "requests", "payload_bytes"), cold)),
                          "warm": dict(zip(("connection", "requests", "payload_bytes"), warm)), **proof},
                         allow_nan=False))
    except (OSError, ValueError, OverflowError, IndexError) as error:
        parser.exit(1, f"One-port receipt refused: {error}\n")


if __name__ == "__main__":
    main()
