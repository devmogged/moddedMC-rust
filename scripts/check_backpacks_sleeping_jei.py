"""Check the exact owned stopped mixed-wool JEI report; never start a client."""
import argparse
import json
import re
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
SCENE = ROOT / "tests/fixtures/sophisticated-backpacks-sleeping-jei/mixed-wool.txt"
RECIPE = "sophisticated-backpacks:sleeping_upgrade"
UPGRADE = "sophisticatedbackpacks:sleeping_upgrade"
BASE = "sophisticatedbackpacks:upgrade_base"
WOOL = ("minecraft:blue_wool", "minecraft:red_wool", "minecraft:yellow_wool")
TRANSFER = 'client-step 16 screen_click {"jei_transfer":"' + RECIPE + '"}'
HANDLED = 'client assert_result {"pointer":"/handled","equals":true}'
GRID_READ = 'client read_screen {"expected_class":"net.minecraft.client.gui.screens.inventory.CraftingScreen","include_item_properties":true}'
CRAFTING_SCREEN = "net.minecraft.client.gui.screens.inventory.CraftingScreen"
MARKERS = ("SBJEI_LOADED", "SBJEI_MATCHED_FUNDS", "SBJEI_MATCHED_PAID",
           "SBJEI_MIXED_FUNDS", "SBJEI_TRANSFER_GRID", "SBJEI_MIXED_PAID")
MAX_REPORT = 4 << 20


def require(condition, message):
    if not condition:
        raise ValueError(message)


def authored_rows(scene):
    rows = [(number, line.strip()) for number, line in enumerate(scene.splitlines(), 1)
            if line.strip() and not line.lstrip().startswith("#")]
    start = [i for i, (_, line) in enumerate(rows) if line == "start"]
    require(len(start) == 1, "expected one authored start")
    rows = rows[start[0]:]
    require(rows[-1][1] == "stop" and rows[-2][1].startswith("reject-log "),
            "expected normal terminal stop and deferred log check")
    positions = [i for i, (_, line) in enumerate(rows) if line == TRANSFER]
    require(len(positions) == 1, "expected unique actual JEI button action")
    at = positions[0]
    require([line for _, line in rows[at:at + 3]] == [TRANSFER, HANDLED, GRID_READ],
            "expected untouched transferred grid receipt immediately after JEI click")
    clicks = [line for _, line in rows[at + 3:] if " slot_click " in line]
    require(clicks == ['client-step 12 slot_click {"slot":0,"button":0}',
                       'client-step 12 slot_click {"slot":39,"button":0}'],
            "transferred grid must remain untouched before actual output pickup")
    for marker in MARKERS:
        require(sum(line == "expect \\b" + marker + "$" for _, line in rows) == 1,
                "missing exact authored paid/loaded marker: " + marker)
    return rows, at


def check_grid(result):
    require(isinstance(result, dict) and result.get("class") == CRAFTING_SCREEN,
            "expected actual crafting-table screen")
    slots = result.get("slots")
    require(isinstance(slots, list) and len(slots) >= 43, "missing raw crafting slots")

    def slot(index, count):
        value = slots[index]
        require(isinstance(value, dict) and type(value.get("index")) is int
                and value["index"] == index and type(value.get("count")) is int
                and value["count"] == count, f"unexpected raw slot {index} count/index")
        return value

    def logical(index, model):
        value = slot(index, 1)
        props = value.get("properties")
        require(value.get("item") == "minecraft:paper" and isinstance(props, dict)
                and props.get("model") == model, f"wrong logical stack in slot {index}")

    items = [slot(i, 1).get("item") for i in (1, 2, 3)]
    require(all(isinstance(item, str) for item in items) and tuple(sorted(items)) == WOOL,
            "wrong transferred mixed-wool multiset")
    logical(5, BASE)
    logical(0, UPGRADE)
    logical(38, UPGRADE)  # actual previously crafted red search anchor
    for index in (4, 6, 7, 8, 9, 39, 40, 41, 42):
        slot(index, 0)
    cursor = result.get("cursor")
    require(isinstance(cursor, dict) and type(cursor.get("count")) is int
            and cursor["count"] == 0, "unexpected carried stack after transfer")
    return tuple(sorted(items))


def verify(report, scene):
    rows, at = authored_rows(scene)
    require(isinstance(report, dict) and report.get("status") == "PASS"
            and "error" in report and report["error"] is None, "expected complete passing report")
    steps = report.get("steps")
    require(isinstance(steps, list) and len(steps) == len(rows), "incomplete authored step receipts")
    for step, (number, line) in zip(steps, rows):
        require(isinstance(step, dict) and type(step.get("line")) is int
                and step["line"] == number and step.get("step") == line
                and step.get("status") == "PASS" and "detail" in step
                and step["detail"] is None and "result" in step, "wrong/nonpassing step receipt")
        for marker in MARKERS:
            if line == "expect \\b" + marker + "$":
                result = step["result"]
                require(isinstance(result, dict) and isinstance(result.get("line"), str)
                        and re.search(r"\b" + re.escape(marker) + r"$", result["line"]) is not None
                        and "run say" not in result["line"],
                        "missing actual server identity/payment marker: " + marker)
    transfer = steps[at]["result"]
    require(isinstance(transfer, dict) and transfer.get("handled") is True
            and steps[at + 1]["result"] is True, "missing real JEI handled receipt")
    require(steps[-2]["result"] == {"checked_server_console_logs": ["console.log"]}
            and steps[-1]["result"] is None, "missing normal terminal raw-console check")
    artifacts = report.get("artifacts")
    require(isinstance(artifacts, list) and all(isinstance(path, str) for path in artifacts)
            and "server/console.log" in {p.replace("\\", "/") for p in artifacts},
            "missing retained console receipt")
    return check_grid(steps[at + 2]["result"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path, help="report.json in the exact owned stopped run")
    args = parser.parse_args()
    with args.report.open("rb") as stream:
        data = stream.read(MAX_REPORT + 1)
    require(len(data) <= MAX_REPORT, "report too large")
    items = verify(json.loads(data), SCENE.read_text(encoding="utf-8"))
    print("Actual reported JEI grid multiset:", ", ".join(items))
    print("Verify exact matched source/artifact provenance and retained stopped console separately.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as error:
        raise SystemExit(str(error)) from error
