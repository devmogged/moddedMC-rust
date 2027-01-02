"""Temporary read-only diagnostic for the exact ordered-bed performance pair.

This is not the required regression gate. All expected wire chunks must be decoded
by the real client before the original item flood is started.
"""
import hashlib
import json
import re
import statistics
import sys
from pathlib import Path

SCENARIO = "0d0486c60292aa7c62a0d703d46108eb7e3d1f9262924160169edc0c9cd53bc8"
LUT = "92a466686ebbf4b0348353d6efcf5ddf3f197f10"
DIAGNOSTIC = "9e1e9b6989cf346085484af8d1788a99e179772fdddd52655038fc199b1c1d50"


def make(root):
    scen = (root / "tests/bench/ci-perf-gate.txt").read_bytes()
    assert hashlib.sha256(scen).hexdigest() == SCENARIO
    lut = (root / "engine/pumpkin/crates/pumpkin-data/src/generated/chunk_view_lut.rs").read_bytes()
    assert hashlib.sha1(f"blob {len(lut)}\0".encode() + lut).hexdigest() == LUT
    view = re.findall(r"&\[(.*?)\],", lut.decode().split("= [", 1)[1], re.S)[10]
    offsets = [(int(x), int(z)) for x, z in re.findall(r"\((-?\d+)i8, (-?\d+)i8\)", view)]
    assert len(offsets) == len(set(offsets)) == 473
    # Out-of-height air only proves the chunk was decoded and retained. An absent
    # chunk is rejected by Terrain::block. No chunks or blocks are synthesized.
    lines = []
    for i, (dx, dz) in enumerate(offsets):
        x, z = (258 + dx) * 16 + 8, (258 + dz) * 16 + 8
        cmd = f"expect block-within 50 {x} 1024 {z} minecraft:air"
        lines.append(f"bot {cmd}")
        if i % 32 == 31 or i == len(offsets) - 1:
            lines.append(rf"await 100 \[bot\] did: {cmd}")
    text = scen.decode().replace("botstart observer\n", "cmd gamerule minecraft:respawn_radius 0\ncmd setworldspawn 96 135 -16\nbotstart observer\n")
    text = text.replace(r"await 120 \[bot\] joined as observer", r"await 120 \[bot\] joined as observer at Vector3 \{ x: 96\.5, y: [0-9]+\.0, z: -15\.5 \}")
    text = text.replace("cmd function perf_items:setup\n", "\n".join(lines) + "\ncmd function perf_items:setup\n")
    payload = text.encode()
    assert hashlib.sha256(payload).hexdigest() == DIAGNOSTIC
    (root / "tests/bench/recruits-diagnostic-stable-876.txt").write_bytes(payload)


def sample(path, letter):
    s = json.loads(path.read_text())
    log = (path.parent / "scenario.log").read_text()
    t = s["traffic"][0]
    bins = {q["packet"]: q["frames"] for q in t["frames_by_packet_id"]}
    channels = {q["channel"]: q["frames"] for q in t["custom_payload_channels"]}
    expected_path = Path(s["inputs"]["scenario"]["path"])
    payload = expected_path.read_bytes()
    expected = set(re.findall(r"^bot expect block-within 50 (-?\d+ 1024 -?\d+) minecraft:air$", payload.decode(), re.M))
    observed = set(re.findall(r"^\[bot\] did: expect block-within 50 (-?\d+ 1024 -?\d+) minecraft:air$", log, re.M))
    initial = re.findall(r"^\[bot\] joined as observer at Vector3 \{ x: ([-\d.]+), y: ([-\d.]+), z: ([-\d.]+) \}\s*$", log, re.M)
    final = re.findall(r"^\[bot\] teleported to Vector3 \{ x: ([-\d.]+), y: ([-\d.]+), z: ([-\d.]+) \}\s*$", log, re.M)
    row = dict(side=letter, port=s["inputs"]["port"], start=initial, teleports=final,
               observed=len(observed), expected=len(expected), mismatched_cells=len(expected ^ observed),
               wire_bytes=t["wire_bytes"], kib_min=t["bytes_per_minute"] / 1024, frames=bins, channels=channels,
               loaded_chunk_samples=s["loaded_chunk_samples"], second_wire_bytes=t["second_wire_bytes"],
               cpu=s["windows"][-1]["cpu_seconds"], tps=s["windows"][-1]["tps"], items=s["probes"]["items"])
    print(json.dumps(row, sort_keys=True), flush=True)
    assert hashlib.sha256(payload).hexdigest() == s["inputs"]["scenario"]["sha256"] == DIAGNOSTIC
    assert s["inputs"]["seed"] == 20261126 and s["inputs"]["view_distance"] == s["inputs"]["simulation_distance"] == 10
    assert len(s["traffic"]) == 1 and s["probes"] == {"items": 7500}
    assert len(expected) == 473 and expected == observed
    assert len(initial) == 1 and initial[0][0] == "96.5" and initial[0][2] == "-15.5"
    assert ("4128.5", "282.0", "4128.5") in final
    return row


def compare(rows):
    assert len(rows) == 8 and "".join(row["side"] for row in rows) == "ABBAABBA"
    assert len({tuple(row["start"][0]) for row in rows}) == 1, "Different initial positions; raw trials are not comparable"
    assert len({row["port"] for row in rows}) == 8
    rates = {key: [row["kib_min"] for row in rows if row["side"] == key] for key in "AB"}
    medians = {key: statistics.median(values) for key, values in rates.items()}
    print("Diagnostic only; no waiver of required gate. Median KiB/min (A baseline, B candidate):", medians)
    late = [row["port"] for row in rows if row["frames"].get("level_chunk_with_light", 0) or row["frames"].get("chunk_batch_start", 0) or row["channels"].get("moddedmc:compact_chunk", 0)]
    print("Later chunk-delivery observations (all included):", late)
    print("Frame counts and total TCP bytes are observed; per-kind byte allocation is approximate.")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "make":
        make(Path(sys.argv[2]))
    elif len(sys.argv) == 4 and sys.argv[1] == "sample" and sys.argv[2] in ("A", "B"):
        sample(Path(sys.argv[3]), sys.argv[2])
    elif len(sys.argv) == 3 and sys.argv[1] == "compare":
        compare([json.loads(x) for x in Path(sys.argv[2]).read_text().splitlines()])
    else:
        raise SystemExit("expected make ROOT, sample A|B SUMMARY, or compare JSONL")
