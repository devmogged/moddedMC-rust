"""Validate an owned whole-ZIP one-port stock-client receipt; never run it.

This is an offline evidence checker for the retained scene/protocol from held
draft 07f5b915, not the whole-ZIP transport implementation or a qualification
of an old build. The current tracked stock bundle format is required. A matched
host/client build and actual execution remain separate acceptance gates.
"""

import argparse
import hashlib
import json
import re
from pathlib import Path

from check_game_pack_one_port import (
    ARTIFACTS as ONE_PORT_ARTIFACTS, COUNTER, DEAD_PACK_ID, SLICE,
    JOIN, LEFT, metadata_hash, object_payload,
)
from check_prebuilt_stock_smoke import (
    ANSWER, CLIENT_INFO, MAX_LOG, SERVER_INFO, SERVER_MODS, SERVER_PACK,
    SERVER_READY, normalized, owned_file, parse_json, read_owned, require,
    require_clean_native_stop, steps_from, verify_bundle,
)

SCENE = Path(__file__).resolve().parents[1] / "tests/client/game-pack-whole-zip-one-port.txt"
# Exact Git blob, not an assumption that the held implementation is current.
SCENE_BLOB = "5db74d65d81ee6bdd08b85ab1eb45f84951a2e06"
PROTOCOL_SOURCE = "07f5b9155e9ac0e6b07a5bbfc91311db9a08b67c"
ARTIFACTS = ONE_PORT_ARTIFACTS | {"client/client-bundle.json", "client/companion-build.json"}
MAX_ZIP = 128 * 1024 * 1024
# Protocol v1: ZIP_ASSETS, GAME_PACK_ASSETS, GAME_PACK_WHOLE_ZIP.
REQUIRED_FLAGS = 8 | 0x20000 | 0x200000
# No HASHED_ASSETS or hashed cold-archive slice mode.
FORBIDDEN_FLAGS = 1 | 0x100000
WHOLE_MARK = "Loaded verified whole moddedMC resource ZIP over the game connection "
WHOLE = re.compile(WHOLE_MARK + r"([0-9a-f]{64})")
FALLBACK_MARKS = (
    "Loaded verified moddedMC fallback ZIP",
    "Loaded verified moddedMC asset pack",
    "Loaded verified moddedMC assets over the game connection",
    "Incremental resource pack download timed out, downloading ZIP",
)
LIMIT_MARK = "moddedmc: asset catalog exceeds companion limits"
LIMIT = re.compile(r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+WARN\s+)?" + LIMIT_MARK)
AVAILABLE_MARK = "moddedmc: whole ZIP game transport available"
AVAILABLE = re.compile(SERVER_INFO + AVAILABLE_MARK + r" bytes=([0-9]{1,9})")
FIXTURE = re.compile(SERVER_INFO + r"moddedmc: loaded host-whole-zip-fixture \S+ from .+\.mmc")


def require_scene(scenario):
    require(isinstance(scenario, str), "Missing exact whole-ZIP scenario")
    data = scenario.encode("utf-8")
    require(hashlib.sha1(b"blob " + str(len(data)).encode("ascii") + b"\0" + data).hexdigest()
            == SCENE_BLOB, "Changed/missing held whole-ZIP scene provenance")


def verify_report(report, scenario, run_name):
    require_scene(scenario)
    require(isinstance(report, dict) and report.get("status") == "PASS"
            and report.get("error", "missing") is None, "Not a complete PASS report")
    name, directory = report.get("scenario"), report.get("directory")
    name = name.replace("\\", "/") if isinstance(name, str) else ""
    require((name == "tests/client/game-pack-whole-zip-one-port.txt"
             or name.endswith("/tests/client/game-pack-whole-zip-one-port.txt"))
            and isinstance(directory, str)
            and directory.replace("\\", "/").rstrip("/").split("/")[-1] == run_name,
            "Not the owned whole-ZIP one-port scene")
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
                and row.get("detail", "missing") is None, f"Wrong whole-ZIP receipt at line {line}")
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
                    "Missing actual translated whole-ZIP content witness")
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
            and messages == ["Cold witness: Whole ZIP OK", "Warm witness: Whole ZIP OK"],
            "Incomplete distinct two-join cold/warm scene")
    return states



def verify_epochs(client):
    epochs = []
    for line in normalized(client):
        require(not any(mark in line for mark in FALLBACK_MARKS),
                "Hashed or HTTP fallback actually used")
        if "moddedMC companion protocol " not in line and WHOLE_MARK.strip() not in line:
            continue
        matched = CLIENT_INFO.fullmatch(line)
        require(matched is not None, "Non-client or malformed configuration/materialization receipt")
        message = matched[1]
        if message.startswith("moddedMC companion protocol "):
            ans = ANSWER.fullmatch(message)
            require(ans is not None and (not epochs or epochs[-1]["digests"]),
                    "Malformed or incomplete prior configuration epoch")
            flags = int(ans[1])
            require(0 < flags < 2**31 and flags & REQUIRED_FLAGS == REQUIRED_FLAGS
                    and not flags & FORBIDDEN_FLAGS, "Not archive-only game ZIP negotiation")
            epochs.append({"flags": flags, "digests": []})
        else:
            verified = WHOLE.fullmatch(message)
            require(verified is not None and epochs, "Invalid whole-ZIP materialization receipt")
            epochs[-1]["digests"].append(verified[1])
    require(len(epochs) == 2 and all(e["digests"] for e in epochs)
            and epochs[0]["flags"] == epochs[1]["flags"],
            "Expected two complete same-capability configuration epochs")
    digests = {digest for epoch in epochs for digest in epoch["digests"]}
    require(len(digests) == 1, "Whole ZIP changed across cold/warm joins")
    return next(iter(digests)), [
        {"flags": e["flags"], "transport": "whole-zip-game",
         "verified_materializations": len(e["digests"])} for e in epochs
    ]


def verify_log(server):
    require_clean_native_stop(server)
    lines = normalized(server)
    ready = [i for i, line in enumerate(lines) if SERVER_READY.match(line)]
    packs = [(i, int(m[1]), m[2]) for i, line in enumerate(lines) if (m := SERVER_PACK.fullmatch(line))]
    mods = [(i, int(m[1])) for i, line in enumerate(lines) if (m := SERVER_MODS.fullmatch(line))]
    fixtures = [i for i, line in enumerate(lines) if FIXTURE.fullmatch(line)]
    limits = [i for i, line in enumerate(lines) if LIMIT.fullmatch(line)]
    available = [(i, int(m[1])) for i, line in enumerate(lines) if (m := AVAILABLE.fullmatch(line))]
    require(len(ready) == len(packs) == len(mods) == len(fixtures) == len(limits) == len(available) == 1
            and mods[0][1] == 1 and 1 < packs[0][1] <= 65535
            and 0 < available[0][1] <= MAX_ZIP
            and max(mods[0][0], fixtures[0]) < limits[0] < available[0][0] < packs[0][0] < ready[0],
            "Missing one dedicated catalog-ineligible fixture, whole ZIP offer and native boot")
    require(sum(LIMIT_MARK in line for line in lines) == 1
            and sum(AVAILABLE_MARK in line for line in lines) == 1
            and not any("moddedmc: whole ZIP game transport not offered" in line
                        or "moddedmc: cannot read local asset JAR" in line
                        or ("moddedmc: using local " in line and " resource assets" in line)
                        for line in lines), "Ambiguous whole ZIP offer or local asset input")
    counters = [(i, tuple(map(int, m.groups()))) for i, line in enumerate(lines)
                if (m := COUNTER.fullmatch(line))]
    joins = [i for i, line in enumerate(lines) if JOIN.fullmatch(line)]
    left = [i for i, line in enumerate(lines) if LEFT.fullmatch(line)]
    require(len(counters) == len(joins) == 2 and left
            and ready[0] < counters[0][0] < joins[0] < left[0] < counters[1][0] < joins[1]
            and len(left) <= 2 and (len(left) == 1 or left[1] > joins[1]),
            "Missing ordered native cold/leave/warm connection receipts")
    require(sum("Configuration game pack loaded" in line for line in lines) == 2
            and sum(re.fullmatch(SERVER_INFO + r".+ joined the game", line) is not None
                    for line in lines) == 2, "Ambiguous game-pack counters/participants")
    cold, warm = counters[0][1], counters[1][1]
    require(cold[0] != warm[0] and all(0 <= c[0] < 2**64 for c in (cold, warm))
            and warm[1:] == (0, 0), "Not distinct cold and exactly zero-request/byte warm connections")
    return packs[0][2], available[0][1], cold, warm


def verify_archive(archive, zip_sha1, client_digest, offered_size, zip_size, cold):
    require(isinstance(archive, dict) and metadata_hash(archive.get("sha1"), 20) == zip_sha1
            and metadata_hash(archive.get("sha256"), 32) == client_digest
            and type(archive.get("size")) is int and type(offered_size) is int
            and type(zip_size) is int and 0 < zip_size <= MAX_ZIP
            and zip_size == offered_size == archive["size"],
            "Server offer, retained ZIP index/size and verified client digest do not match")
    sizes = [min(SLICE, zip_size - offset) for offset in range(0, zip_size, SLICE)]
    # Engine payload_bytes counts frame.data length, including the 12-byte
    # header. Whole-ZIP requests have no catalog/manifest/object transfer.
    requests, payload = len(sizes), sum(map(object_payload, sizes))
    require(cold[1:] == (requests, payload),
            f"Cold whole-ZIP counters differ: expected {requests}/{payload}")
    return {"server_zip_sha1": zip_sha1, "verified_client_zip_sha256": client_digest,
            "server_zip_bytes": zip_size, "expected_cold_requests": requests,
            "expected_cold_payload_bytes": payload}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, help="Original retained owned whole-ZIP one-port run")
    parser.add_argument("--bundle-sha256", required=True)
    parser.add_argument("--companion-commit", required=True)
    parser.add_argument("--testkit-commit", required=True)
    args = parser.parse_args()
    try:
        root = args.run.absolute()

        def get(path, limit=MAX_LOG):
            return read_owned(root, path, limit)

        # SCENE intentionally must be present in the future matching checkout.
        # No fetch, synthetic receipt substitution or historical build replay.
        scene = SCENE.read_text(encoding="utf-8")
        states = verify_report(parse_json(get("report.json", 4 * 1024 * 1024)), scene, root.name)
        pins = (args.bundle_sha256, args.companion_commit, args.testkit_commit)
        verify_bundle(parse_json(get("client/client-bundle.json", 16 * 1024)),
                      parse_json(get("client/companion-build.json", 16 * 1024)),
                      get("launcher.log").decode("utf-8-sig"), pins)
        digest, epochs = verify_epochs(get("client/game/logs/latest.log").decode("utf-8-sig"))
        zip_sha1, offered, cold, warm = verify_log(get("server/console.log").decode("utf-8-sig"))
        cache = "server/cache/moddedmc"
        archive = parse_json(get(f"{cache}/resource-pack-index.json", 2048))
        # Stat only; server index metadata is compared to the actual verified
        # client receipt. Never open or decode ZIP/archive/media bytes here.
        zip_size = owned_file(root, f"{cache}/resource-pack-{zip_sha1}.zip", MAX_ZIP).stat().st_size
        proof = verify_archive(archive, zip_sha1, digest, offered, zip_size, cold)
        print(json.dumps({"scope": "retained isolated one-port whole ZIP cold/warm receipt",
                          "receipt_protocol_source": PROTOCOL_SOURCE, "scene_blob": SCENE_BLOB,
                          "bundle_sha256": pins[0], "companion_commit": pins[1], "testkit_commit": pins[2],
                          "client_ticks": states, "fixture_dead_http_offer": True,
                          "pack_id": DEAD_PACK_ID, "epochs": epochs,
                          "cold": dict(zip(("connection", "requests", "payload_bytes"), cold)),
                          "warm": dict(zip(("connection", "requests", "payload_bytes"), warm)),
                          "matched_native_build_provenance_checked": False, **proof}, allow_nan=False))
    except (OSError, ValueError, OverflowError, IndexError) as error:
        parser.exit(1, f"Whole-ZIP one-port receipt refused: {error}\n")


if __name__ == "__main__":
    main()
