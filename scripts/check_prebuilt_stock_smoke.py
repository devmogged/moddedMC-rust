"""Offline #3115 stock prebuilt smoke receipt; no game, archive, or media access."""

import argparse
import hashlib
import json
import re
import stat
from pathlib import Path

from check_fd_safety_net_landing import invalid_constant, require, steps_from, unique_object

SMOKE = Path(__file__).resolve().parents[1] / "tests/client/harness-smoke.txt"
# Exact tracked stock smoke source. A different scene needs separate review.
SMOKE_BLOB = "fdfa90bf021562aaf612f91def3390621fa69f34"
MAX_JSON = 16 * 1024
MAX_LOG = 64 * 1024 * 1024
MAX_MANIFEST = 24 * 1024 * 1024
HEX64 = re.compile(r"[0-9a-f]{64}")
HEX40 = re.compile(r"[0-9a-f]{40}")
RUNTIME = {"minecraft": "26.4.1", "loader": "0.20.1", "loom": "1.20.2", "fabric_api": "0.170.0+26.4.1"}
ARTIFACTS = {
    "client/client-bundle.json", "client/companion-build.json", "client/game/logs/latest.log",
    "client/screenshots/diamond.png", "launcher.log", "server/console.log", "server/console-1.log",
}
ANSI = re.compile(r"\x1b\[[0-9;]*m")
# Stock Fabric log layouts may include or omit the named logger. Require the
# full INFO payload, not a partial chat/exception/command-echo substring.
CLIENT_INFO = re.compile(
    r"\[\d{2}:\d{2}:\d{2}(?:\.\d+)?\]\s+\[[^\]\r\n]{1,120}/INFO\]:?\s+"
    r"(?:(?:\(moddedmc-companion\)|\[moddedmc-companion\]):?\s+)?(.+)"
)
ANSWER = re.compile(r"moddedMC companion protocol 1, active capabilities ([0-9]+)")
MATERIALIZED = re.compile(r"Loaded verified moddedMC (asset pack|assets over the game connection) ([0-9a-f]{64})")
SERVER_INFO = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
SERVER_PACK = re.compile(SERVER_INFO + r"moddedmc: serving resource pack on port ([0-9]+) \(SHA-1 ([0-9a-f]{40})\)")
SERVER_MODS = re.compile(SERVER_INFO + r"moddedmc: loaded ([1-9][0-9]*) mods in .+")
SERVER_READY = re.compile(SERVER_INFO + r"Started server; took(?:\s|$)")


def hex_value(value, pattern, label):
    require(isinstance(value, str) and pattern.fullmatch(value), f"Invalid {label}")
    return value


def parse_json(data):
    return json.loads(data, object_pairs_hook=unique_object, parse_constant=invalid_constant)


def owned_file(root, relative, limit):
    """Fixed path below a locally owned, stable run; reject link/reparse entries.

    This is a custody check for a quiescent run, not protection against
    concurrent path replacement between validation and opening.
    """
    path = root
    require(root.is_absolute() and root.resolve(strict=True) == root, "Run must be canonical")
    parts = Path(relative).parts
    require(parts and not Path(relative).is_absolute() and ".." not in parts, "Unexpected relative path")
    for part in ("", *parts):
        path = path / part
        meta = path.lstat()
        require(not stat.S_ISLNK(meta.st_mode) and not (getattr(meta, "st_file_attributes", 0) & 0x400),
                "Linked retained artifact")
    require(stat.S_ISREG(meta.st_mode) and 0 < meta.st_size <= limit, f"Missing or oversized {relative}")
    require(meta.st_nlink == 1, "Hardlinked retained artifact")
    return path


def read_owned(root, relative, limit):
    with owned_file(root, relative, limit).open("rb") as stream:
        data = stream.read(limit + 1)
    require(0 < len(data) <= limit, f"Missing or oversized {relative}")
    return data


def normalized(text):
    return [ANSI.sub("", line).strip() for line in text.splitlines()]


def verify_bundle(bundle, build, launcher, pins):
    digest, companion, testkit = pins
    for value, pattern, label in ((digest, HEX64, "expected bundle SHA"),
                                  (companion, HEX40, "expected Companion commit"),
                                  (testkit, HEX40, "expected testkit commit")):
        hex_value(value, pattern, label)
    require(isinstance(bundle, dict) and type(bundle.get("schema")) is int and bundle["schema"] == 1
            and bundle.get("origin") == "prebuilt-bundle"
            and (bundle.get("bundle_sha256"), bundle.get("companion_commit"),
                 bundle.get("testkit_commit")) == pins, "Bundle receipt does not match independent pins")
    for key, version in RUNTIME.items():
        require(bundle.get(key) == version, f"Wrong stock runtime {key}")
    for key in ("companion_input_sha256", "testkit_input_sha256", "companion_sha256", "testkit_sha256"):
        hex_value(bundle.get(key), HEX64, key)
    for key in ("companion_version", "testkit_version"):
        version = bundle.get(key)
        require(isinstance(version, str) and 0 < len(version) <= 128 and version == version.strip(),
                f"Missing {key}")
    require(isinstance(build, dict) and type(build.get("schema")) is int and build["schema"] == 1
            and build.get("origin") == "prebuilt-bundle" and build.get("id") == "moddedmc-companion"
            and build.get("cacheable_context") is False
            and build.get("checkout_commit") == companion
            and build.get("input_sha256") == bundle["companion_input_sha256"]
            and build.get("jar_sha256") == bundle["companion_sha256"]
            and build.get("version") == bundle["companion_version"]
            and build.get("minecraft") == bundle["minecraft"],
            "Companion receipt is not the staged prebuilt bundle copy")
    marks = [line for line in normalized(launcher) if line.startswith("Verified prebuilt stock client bundle")]
    require(marks == [f"Verified prebuilt stock client bundle SHA-256 {digest}."],
            "Missing or ambiguous actual launcher bundle verification")


def require_scene_blob(scenario, expected_blob):
    require(isinstance(scenario, str), "Missing exact receipt scene")
    data = scenario.encode("utf-8")
    actual = hashlib.sha1(b"blob " + str(len(data)).encode("ascii") + b"\0" + data).hexdigest()
    require(actual == expected_blob, "Changed/missing exact receipt scene provenance")


def verify_report(report, scenario, run_name):
    require_scene_blob(scenario, SMOKE_BLOB)
    require(isinstance(report, dict) and report.get("status") == "PASS"
            and report.get("error", "missing") is None, "Incomplete/not-PASS smoke report")
    name = report.get("scenario")
    directory = report.get("directory")
    scenario_name = name.replace("\\", "/") if isinstance(name, str) else ""
    require((scenario_name == "tests/client/harness-smoke.txt"
             or scenario_name.endswith("/tests/client/harness-smoke.txt"))
            and isinstance(directory, str) and directory.replace("\\", "/").rstrip("/").split("/")[-1] == run_name,
            "Report is not the exact owned smoke run")
    listed = report.get("artifacts")
    require(isinstance(listed, list) and all(isinstance(p, str) for p in listed), "Missing report artifacts")
    paths = [p.replace("\\", "/") for p in listed]
    require(len(paths) == len(set(paths)) and ARTIFACTS <= set(paths)
            and {p for p in paths if re.fullmatch(r"server/console(?:-[1-9][0-9]*)?\.log", p)}
            == {"server/console.log", "server/console-1.log"}, "Incomplete/duplicate smoke artifacts")
    rows, expected = report.get("steps"), steps_from(scenario)
    require(isinstance(rows, list) and len(rows) == len(expected), "Incomplete exact smoke steps")
    states = []
    for row, (line, step) in zip(rows, expected):
        require(isinstance(row, dict) and type(row.get("line")) is int and row["line"] == line
                and row.get("step") == step and row.get("status") == "PASS"
                and row.get("detail", "missing") is None, f"Wrong smoke receipt at line {line}")
        result = row.get("result")
        if step in ("client join", "client disconnect", "client reconnect"):
            want = step != "client disconnect"
            require(isinstance(result, dict) and result.get("connected") is want
                    and result.get("username") == "TestClient"
                    and result.get("native_window_unfocused") is True
                    and result.get("dimension", "missing") == ("minecraft:overworld" if want else None)
                    and type(result.get("client_tick")) is int and result["client_tick"] >= 0,
                    f"Missing actual isolated same-client {step}")
            states.append((step, result["client_tick"]))
        elif step.startswith("client assert_model "):
            require(isinstance(result, dict) and result.get("block") == "minecraft:diamond_block"
                    and isinstance(result.get("models"), list) and "minecraft:block/diamond_block" in result["models"]
                    and result.get("missing") is False and type(result.get("quads")) is int and result["quads"] > 0,
                    "Missing real stock diamond model")
        elif step.startswith("client screenshot "):
            require(isinstance(result, dict) and result.get("path") == "screenshots/diamond.png"
                    and result.get("width") == 1280 and result.get("height") == 720
                    and result.get("hide_hud") is True
                    and "client/screenshots/diamond.png" in [str(p).replace("\\", "/") for p in row.get("artifacts", [])],
                    "Missing actual stock diamond capture")
        elif step == "cmd data get entity TestClient equipment.chest.id":
            output = result.get("output") if isinstance(result, dict) else None
            require(isinstance(output, list) and sum(
                line == 'TestClient has the following entity data: "minecraft:leather_chestplate"'
                for line in output) == 1, "Missing actual persisted chestplate reply")
        elif step.startswith("expect "):
            line = result.get("line") if isinstance(result, dict) else None
            require(isinstance(line, str) and re.search(step[7:], line), "Missing actual persisted-equipment check")
    require([step for step, _ in states] == ["client join", "client disconnect", "client reconnect"]
            and states[0][1] < states[1][1] < states[2][1], "Missing distinct same-client join/reconnect")
    return [n for _, n in states]


def verify_epochs(log):
    epochs = []
    for line in normalized(log):
        require("Loaded verified moddedMC fallback ZIP" not in line
                and "Incremental resource pack download timed out, downloading ZIP" not in line,
                "Actual fallback ZIP used")
        matched = CLIENT_INFO.fullmatch(line)
        if not matched:
            continue
        message = matched[1]
        if message.startswith("moddedMC companion protocol "):
            ans = ANSWER.fullmatch(message)
            require(ans is not None, "Unexpected configuration answer")
            require(not epochs or epochs[-1]["manifests"], "Earlier configuration epoch had no verified manifest")
            flags = int(ans[1])
            # Protocol.HASHED_ASSETS=1, ZIP_ASSETS=8, GAME_PACK_ASSETS=0x20000.
            require(0 < flags < 2**31 and flags & 1 and not flags & 8,
                    "Configuration answer did not negotiate hashed assets")
            # The current Protocol.answer logs only FLAGS-masked answers
            # (bits 0..20); archive slices (0x100000) require GAME_PACK_ASSETS.
            require(not flags & ~0x1fffff and (not flags & 0x100000 or flags & 0x20000),
                    "Impossible configuration answer capability combination")
            epochs.append({"flags": flags, "manifests": []})
        elif message.startswith("Loaded verified moddedMC "):
            materialized = MATERIALIZED.fullmatch(message)
            require(materialized is not None, "Unexpected or malformed verified pack receipt")
            require(epochs, "Manifest receipt without preceding configuration answer")
            mode = "game" if materialized[1] == "assets over the game connection" else "http"
            require((mode == "game") == bool(epochs[-1]["flags"] & 0x20000),
                    "Manifest receipt conflicts with its negotiated transport")
            epochs[-1]["manifests"].append(materialized[2])
    require(len(epochs) == 2 and all(e["manifests"] for e in epochs),
            "Expected verified materialization on both configuration-answer epochs")
    digests = {digest for epoch in epochs for digest in epoch["manifests"]}
    require(len(digests) == 1, "Stock same-pack reconnect has different manifest identities")
    digest = next(iter(digests))
    return digest, [{"flags": e["flags"], "transport": "game" if e["flags"] & 0x20000 else "http",
                     "verified_materializations": len(e["manifests"])} for e in epochs]


def require_clean_native_stop(text):
    # Mirror Server::finish_stop: a retained PASS report cannot override
    # an explicit save/flush failure in a raw native boot log.
    require(not any(marker in text for marker in (
        "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
    )), "Native boot log reports save or flush failure")


def verify_server(logs, manifest, digest):
    packs, mods = [], []
    for text in logs:
        require_clean_native_stop(text)
        lines = normalized(text)
        ready = [i for i, line in enumerate(lines) if SERVER_READY.match(line)]
        offers = [(i, m) for i, line in enumerate(lines) if (m := SERVER_PACK.fullmatch(line))]
        loads = [(i, m) for i, line in enumerate(lines) if (m := SERVER_MODS.fullmatch(line))]
        require(len(ready) == len(offers) == len(loads) == 1
                and max(offers[0][0], loads[0][0]) < ready[0],
                "Missing actual matching native boot/pack/mod offer receipt")
        packs.append(offers[0][1][2])
        mods.append(int(loads[0][1][1]))
    require(len(logs) == 2 and packs[0] == packs[1] and mods[0] == mods[1],
            "Stock restart did not offer the same pack/mod count")
    require(hashlib.sha256(manifest).hexdigest() == digest, "Generated server manifest bytes do not match client receipt")
    index = parse_json(manifest)
    require(isinstance(index, dict), "Invalid server manifest metadata")
    version = hex_value(index.get("pack_version"), HEX64, "manifest pack_version")
    assets = index.get("assets")
    require(isinstance(assets, list) and 0 < len(assets) <= 120000,
            "Missing or oversized generated catalog")
    # Pack_version is the server's ZIP SHA-256, not a substitute for hashing ZIP
    # bytes. We read metadata only and leave the actual client verification intact.
    return {"server_zip_sha1": packs[0], "manifest_pack_version": version, "catalog_entries": len(assets),
            "mod_count": mods[0]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, help="Owned retained harness-smoke run directory")
    parser.add_argument("--bundle-sha256", required=True)
    parser.add_argument("--companion-commit", required=True)
    parser.add_argument("--testkit-commit", required=True)
    args = parser.parse_args()
    try:
        root = args.run.absolute()
        def get(relative, limit=MAX_JSON):
            return read_owned(root, relative, limit)
        report = parse_json(get("report.json", 4 * 1024 * 1024))
        states = verify_report(report, SMOKE.read_text(encoding="utf-8"), root.name)
        pins = (args.bundle_sha256, args.companion_commit, args.testkit_commit)
        verify_bundle(parse_json(get("client/client-bundle.json")), parse_json(get("client/companion-build.json")),
                      get("launcher.log", MAX_LOG).decode("utf-8-sig"), pins)
        digest, epochs = verify_epochs(get("client/game/logs/latest.log", MAX_LOG).decode("utf-8-sig"))
        proof = verify_server([get(name, MAX_LOG).decode("utf-8-sig") for name in
                               ("server/console-1.log", "server/console.log")],
                              get(f"server/cache/moddedmc/resource-pack-manifest-{digest}.json", MAX_MANIFEST), digest)
        # Screenshot pixels are checked by the existing harness; confirm artifact
        # retention without opening image bytes.
        owned_file(root, "client/screenshots/diamond.png", 32 * 1024 * 1024)
        print(json.dumps({"scope": "retained matched stock smoke and hashed configuration receipts",
                          "bundle_sha256": pins[0], "companion_commit": pins[1], "testkit_commit": pins[2],
                          "client_ticks_join_disconnect_reconnect": states, "manifest_sha256": digest,
                          "epochs": epochs, **proof}, allow_nan=False))
    except (OSError, ValueError, OverflowError) as error:
        parser.exit(1, f"Stock prebuilt smoke receipt refused: {error}\n")


if __name__ == "__main__":
    main()
