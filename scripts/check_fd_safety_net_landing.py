"""Validate the opt-in Safety Net scenario's exact raw client/server report.

The report must come from the separately qualified matching #606-inclusive build.
This checks observed receipts, not binary provenance or native collision internals.
"""

import json
import math
import re
import stat
import sys
from decimal import Decimal
from pathlib import Path

SCENARIO = (
    Path(__file__).resolve().parents[1]
    / "tests/fixtures/farmersdelight-safety-net-landing/scenario.txt"
)
MAX_REPORT = 4 * 1024 * 1024
MAX_SAMPLES = 180
FLOOR_EPS = 0.035
START_EPS = 0.12  # At most one initial client gravity step plus sample tolerance.
NO_BOUNCE = 0.04
WINDOW = 28
# label, preceding horizontal pad, target horizontal center, surface, crouch, rise range
DROPS = (
    ("slab", -2.5, 0.5, 151.5, False, 0.0, NO_BOUNCE),
    ("standing", 2.5, 5.5, 151.5625, False, 0.4, 6.0),
    ("crouched", 8.5, 10.5, 151.5625, True, 0.0, NO_BOUNCE),
)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def unique_object(pairs):
    out = {}
    for key, value in pairs:
        require(key not in out, f"Duplicate report field {key}")
        out[key] = value
    return out


def invalid_constant(token):
    raise ValueError(f"Nonfinite report constant {token}")


def read_report(path):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_size <= MAX_REPORT,
            "Expected a regular bounded local report")
    with path.open("rb") as stream:
        data = stream.read(MAX_REPORT + 1)
    require(len(data) <= MAX_REPORT, "Report exceeds byte limit")
    return json.loads(data, object_pairs_hook=unique_object, parse_constant=invalid_constant)


def steps_from(scenario):
    """The checked-in fixture deliberately has whole-line comments only."""
    steps = []
    for line_nr, line in enumerate(scenario.splitlines(), 1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if not steps and line != "start":
            continue
        steps.append((line_nr, line))
    require(steps and steps[0][1] == "start" and steps[-1][1] == "stop",
            "Expected complete start-to-stop fixture")
    return steps


def raw_number(row, suffix):
    result = row.get("result")
    output = result.get("output") if isinstance(result, dict) else None
    require(isinstance(output, list) and all(isinstance(s, str) for s in output),
            f"Missing actual server command output at line {row['line']}")
    pattern = re.compile(
        r"TestClient has the following entity data: (-?[0-9]+(?:\.[0-9]+)?)" + suffix
    )
    found = [m.group(1) for s in output if (m := pattern.fullmatch(s))]
    require(len(found) == 1, f"Missing or ambiguous server numeric receipt at line {row['line']}")
    return Decimal(found[0])


def number(value):
    require(type(value) in (float, int) and math.isfinite(value),
            "Expected finite numeric motion sample")
    return value


def boolean(value):
    require(type(value) is bool, "Expected actual boolean motion sample")
    return value


def tick(value):
    require(type(value) is int and 0 <= value <= 2**63 - 1,
            "Expected nonnegative actual client tick")
    return value


def pad(sample, x, y=None):
    return (abs(sample["x"] - x) <= 0.35 and abs(sample["z"] - 0.5) <= 0.35
            and (y is None or abs(sample["feet_y"] - y) <= FLOOR_EPS))


def trace_check(trace, drop):
    label, prep_x, x, floor, sneaking, min_rise, max_rise = drop
    require(isinstance(trace, dict) and trace.get("finished") is True
            and trace.get("error", "missing") is None
            and trace.get("crouching") is sneaking, f"{label}: incomplete observation")
    raw = trace.get("samples")
    require(isinstance(raw, list) and 1 <= len(raw) <= MAX_SAMPLES,
            f"{label}: missing/unbounded raw tick trace")
    for s in raw:
        require(isinstance(s, dict), f"{label}: invalid sample")
        tick(s.get("tick"))
        for key in ("x", "feet_y", "z", "velocity_y"):
            number(s.get(key))
        for key in ("grounded", "sneak_held", "sneaking", "crouching"):
            boolean(s.get(key))
    require(all(b["tick"] == a["tick"] + 1 for a, b in zip(raw, raw[1:])),
            f"{label}: missing/repeated actual tick")
    start_tick, contact_tick = tick(trace.get("start_tick")), tick(trace.get("contact_tick"))
    by_tick = {s["tick"]: i for i, s in enumerate(raw)}
    require(start_tick in by_tick and contact_tick in by_tick, f"{label}: missing start/contact")
    si, ci = by_tick[start_tick], by_tick[contact_tick]
    require(0 < si < ci and len(raw) - ci - 1 == WINDOW
            and type(trace.get("ticks_after_contact")) is int
            and trace["ticks_after_contact"] == WINDOW, f"{label}: invalid bounded contact window")
    start, contact = raw[si], raw[ci]
    prep = [j for j, s in enumerate(raw[:si]) if pad(s, prep_x, 151) and s["grounded"]]
    require(bool(prep), f"{label}: no actual preceding grounded pad")
    previous = raw[prep[-1]]
    require(previous["sneak_held"] is sneaking and previous["sneaking"] is sneaking
            and previous["crouching"] is sneaking,
            f"{label}: no actual preceding grounded held pose witness")
    # A teleport may leave one stale grounded flag at the target before the
    # first airborne observation. Retain it only at the exact high start,
    # not a second drop, wrong lane, or change of held state.
    require(all(pad(s, x) and abs(s["feet_y"] - (floor + 6)) <= START_EPS
                and s["sneak_held"] is sneaking and s["sneaking"] is sneaking
                for s in raw[prep[-1] + 1:si]),
            f"{label}: unexpected pre-start motion after the grounded pad")
    require(not start["grounded"] and pad(start, x)
            and abs(start["feet_y"] - (floor + 6)) <= START_EPS,
            f"{label}: actual start was not the six-block airborne drop")
    # Contact means the observer's near-floor position witness, not an inferred
    # collision or fabricated grounded flag. Retain and check actual raw fields.
    require(pad(contact, x, floor), f"{label}: contact missed the actual support")
    require(all(pad(s, x) and s["feet_y"] >= floor - FLOOR_EPS
                and s["sneak_held"] is sneaking and s["sneaking"] is sneaking
                for s in raw[si:]), f"{label}: left lane, fell through, or changed held Sneak")
    require(all(abs(b["feet_y"] - a["feet_y"]) <= 2
                for a, b in zip(raw[si:], raw[si + 1:])),
            f"{label}: discontinuous fall/rebound")
    require(any(b["feet_y"] < a["feet_y"] - 0.02
                for a, b in zip(raw[si:ci], raw[si + 1:ci + 1])),
            f"{label}: no actual descent")
    require(not any(pad(s, x, floor) for s in raw[si:ci]),
            f"{label}: earlier raw surface sample did not match declared first contact")
    require(contact["crouching"] is sneaking,
            f"{label}: wrong actual crouch pose at contact (key alone is not pose)")
    if not sneaking:
        require(not any(s["crouching"] for s in raw[si:]), f"{label}: unexpected crouch pose")
    peak_rise = max(s["feet_y"] for s in raw[ci:]) - contact["feet_y"]
    peak_velocity = max(s["velocity_y"] for s in raw[ci:])
    for field, measured in (
        ("start_y", start["feet_y"]), ("contact_y", contact["feet_y"]),
        ("peak_rise", peak_rise), ("peak_upward_velocity", peak_velocity),
    ):
        require(abs(number(trace.get(field)) - measured) <= 1e-9,
                f"{label}: summary disagrees with raw {field}")
    require(min_rise <= peak_rise <= max_rise, f"{label}: incorrect measured rebound")
    if min_rise > 0:
        require(peak_velocity > 0, f"{label}: no actual upward velocity")
    else:
        require(peak_velocity <= NO_BOUNCE
                and any(s["grounded"] and s["crouching"] is sneaking
                        and pad(s, x, floor) for s in raw[ci:]),
                f"{label}: upward rebound or missing actual grounded settling witness")
    return {
        "label": label, "start_tick": start_tick, "contact_tick": contact_tick,
        "raw_drop_height": start["feet_y"] - floor, "contact": contact,
        "peak_rise": peak_rise, "peak_upward_velocity": peak_velocity,
        "samples": len(raw),
    }


def verify(report, scenario):
    require(isinstance(report, dict) and report.get("status") == "PASS"
            and "error" in report and report["error"] is None,
            "Harness report is incomplete or not PASS")
    rows = report.get("steps")
    expected = steps_from(scenario)
    require(isinstance(rows, list) and len(rows) == len(expected),
            "Missing/extra scenario report rows")
    for row, (line, step) in zip(rows, expected):
        require(isinstance(row, dict) and type(row.get("line")) is int
                and row["line"] == line and row.get("step") == step
                and row.get("status") == "PASS" and row.get("detail", "missing") is None,
                f"Unexpected, incomplete or failed scenario row {line}: {step}")
        if step.startswith("expect "):
            result = row.get("result")
            actual = result.get("line") if isinstance(result, dict) else None
            require(isinstance(actual, str) and re.search(step[7:], actual) is not None,
                    f"Missing actual matched console witness at row {line}")

    def indices(predicate):
        return [i for i, row in enumerate(rows) if predicate(row["step"])]

    arms = indices(lambda s: s.startswith("client arm_landing "))
    traces = indices(lambda s: s == "client landing_trace")
    assertions = indices(lambda s: s.startswith("client assert_landing "))
    health = indices(lambda s: s == "cmd data get entity TestClient Health")
    positions = indices(lambda s: s == "cmd data get entity TestClient Pos[1]")
    require(len(arms) == len(traces) == len(assertions) == len(positions) == 3
            and len(health) == 6, "Expected three distinct measured drops/six health queries")
    summaries = []
    for i, drop in enumerate(DROPS):
        label, _, _, floor, _, _, _ = drop
        before_i, after_i = health[2*i:2*i+2]
        require(before_i < arms[i] < positions[i] < traces[i] < assertions[i] < after_i
                and (i == 0 or health[2*i-1] < before_i),
                f"{label}: out-of-order independent health or trace")
        armed = rows[arms[i]].get("result")
        require(isinstance(armed, dict) and armed.get("armed") is True,
                f"{label}: missing arming receipt")
        trace = rows[traces[i]].get("result")
        require(json.dumps(trace, sort_keys=True, allow_nan=False)
                == json.dumps(rows[assertions[i]].get("result"), sort_keys=True, allow_nan=False),
                f"{label}: retained terminal trace and consuming assertion differ")
        require(raw_number(rows[positions[i]], "d") == Decimal(str(floor + 6)),
                f"{label}: server did not witness exact six-block start")
        prior = raw_number(rows[before_i], "f")
        after = raw_number(rows[after_i], "f")
        require(prior == 20, f"{label}: server health not full before the drop")
        entry = trace_check(trace, drop)
        entry.update({"health_before": str(prior), "health_after": str(after)})
        summaries.append(entry)
    after = [Decimal(x["health_after"]) for x in summaries]
    require(0 < after[0] < 20 and after[1] == 20 and after[2] == after[0],
            "Ordinary and crouched drops must cause the same nonlethal damage; standing net none")
    heights = [x["raw_drop_height"] for x in summaries]
    require(max(heights) - min(heights) <= START_EPS, "Actual client starting heights differ")
    return {"scope": "matched raw client tick and independent server health receipts only",
            "drops": summaries}


def main():
    if len(sys.argv) != 2:
        raise ValueError("Usage: python scripts/check_fd_safety_net_landing.py <report.json>")
    summary = verify(read_report(Path(sys.argv[1])), SCENARIO.read_text(encoding="utf-8"))
    print(json.dumps(summary, allow_nan=False))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, OverflowError) as error:
        sys.exit(f"Safety Net receipt rejected: {error}")
