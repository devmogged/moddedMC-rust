"""Build inventory checks from a passing original 10.18 equipment capture."""

import argparse
import json
from pathlib import Path
import re


ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "cache/ek-reference/tests"


def read_catalog(report):
    # PowerShell 5.1 may redirect a UTF-8 report as UTF-16LE with a BOM.
    data = json.loads(report.read_bytes())
    if data["status"] != "PASS":
        raise ValueError("Expected a passing original equipment report")
    result, = (step["result"] for step in data["steps"]
               if step["step"].startswith("client item_catalog ") and step["status"] == "PASS")
    items = result["items"]
    if result["count"] != 461 or len(items) != 461 or any(
        not re.fullmatch("magistuarmory:[a-z0-9_]+", key) for key in items
    ):
        raise ValueError("Expected the 461 Epic Knights 10.18 registry entries")
    search = result["creative_tabs"]["minecraft:search"]
    hidden = {"magistuarmory:medieval_bag", "magistuarmory:cat_ears_decoration"}
    if len(search) != 459 or set(search) != set(items) - hidden:
        raise ValueError("Unexpected Creative search catalog")
    tooltips = result["tooltips"]
    if tooltips.keys() != items.keys() or any(not lines for lines in tooltips.values()):
        raise ValueError("Incomplete original tooltip capture")
    return items, search, tooltips


def compare_creative(search, report):
    data = json.loads(report.read_bytes())
    if data["status"] != "PASS":
        raise ValueError("Expected a passing Fabric Creative report")
    tab, = (step["result"]["creative_tab"] for step in data["steps"]
            if step["step"].startswith("client read_screen ") and "creative_tab" in step["result"])
    if tab["count"] != len(search) or tab["models"] != search:
        raise ValueError("Server Mods differs from the original Creative search order")
    print(f"All {len(search)} Creative entries match in order")


def compare_icons(items, original, fabric):
    """Measure rendered inventory slots at GUI scale 2 without comparing world lighting."""
    from PIL import Image, ImageChops

    def pages(directory):
        paths = sorted(directory.rglob("screenshots/catalog-??.png"))
        if [p.name for p in paths] != [f"catalog-{i:02}.png" for i in range(1, 14)]:
            raise ValueError(f"Expected one 13-page inventory capture under {directory}")
        return paths

    ids = sorted(items)
    differences = {}
    for index, (before, after) in enumerate(zip(pages(original), pages(fabric))):
        with Image.open(before) as source, Image.open(after) as target:
            if source.size != (1280, 720) or target.size != source.size:
                raise ValueError("Expected 1280x720 inventory captures")
            diff = ImageChops.difference(source.convert("RGB"), target.convert("RGB"))
            for slot, key in enumerate(ids[index * 36:(index + 1) * 36]):
                x = 480 + slot % 9 * 36
                y = 362 + slot // 9 * 36 if slot < 27 else 478
                area = x, y, x + 32, y + 32
                if len(target.crop(area).getcolors(1024)) == 1:
                    raise ValueError(f"Empty Fabric slot for {key}")
                changed = sum(count for count, rgb in diff.crop(area).getcolors(1024) if any(rgb))
                if changed:
                    differences[key] = changed
    print(f"{len(ids) - len(differences)} of {len(ids)} icons match pixel for pixel")
    print("Changed pixels per differing 32x32 slot", json.dumps(differences, indent=2))


def probes(items):
    yield "seed 12345"
    yield "area 0 150 0 4 152 4"
    yield "start"
    yield "cmd setblock 1 150 1 minecraft:barrel"
    for item in sorted(items):
        yield f"cmd item replace block 1 150 1 container.0 with {item}"
        yield "probe data get block 1 150 1 Items[0].id"
    yield "stop"


def inventory(items, tooltips, diagnostics=None):
    yield "seed 12345"
    yield "area -4 145 -4 4 158 4"
    yield "properties gamemode=survival"
    yield "gamerules deterministic"
    yield "start"
    yield "cmd difficulty peaceful"
    yield "cmd fill -3 149 -3 3 149 3 minecraft:stone"
    yield "cmd fill -3 150 -3 3 154 3 minecraft:air"
    yield "client join"
    if diagnostics is None:
        yield 'client wait_resource_pack {"required":true,"timeout_ms":60000}'
    yield 'client camera {"pos":[0.5,150,0.5],"yaw":0,"pitch":0}'
    yield "client wait_chunks"
    yield 'client-step 10 open_screen {"screen":"inventory"}'
    ids = sorted(items)
    for start in range(0, len(ids), 36):
        page = ids[start:start + 36]
        for i, item in enumerate(page):
            slot = f"inventory.{i}" if i < 27 else f"hotbar.{i - 27}"
            yield f"cmd item replace entity TestClient {slot} with {item}"
        yield 'client-step 10 wait_ticks {"ticks":10}'
        yield f'client screenshot {{"name":"catalog-{start // 36 + 1:02}"}}'
        if diagnostics is not None:
            continue
        yield 'client read_screen {"include_item_properties":true,"include_tooltips":true}'
        for i, item in enumerate(page):
            expected = items[item].copy()
            tooltip = tooltips[item].copy()
            # The hidden decoration has no label in the original language file.
            if item == "magistuarmory:cat_ears_decoration":
                if expected["name"] != "item.magistuarmory.cat_ears_decoration":
                    raise ValueError("Revisit the fallback for the untranslated decoration")
                expected["name"] = "Cat Ears Decoration"
                tooltip[0] = expected["name"]
            yield "client assert_result " + json.dumps({
                "pointer": f"/slots/{9 + i}/properties", "equals": expected
            }, separators=(",", ":"))
            yield "client assert_result " + json.dumps({
                "pointer": f"/slots/{9 + i}/tooltip", "equals": tooltip
            }, separators=(",", ":"))
    yield "client close_screen"
    yield diagnostics or "client assert_no_render_errors"
    yield "client disconnect"
    yield "stop"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("equipment_report", type=Path, help="Original client equipment report")
    parser.add_argument("--creative-report", type=Path, help="Fabric Creative inventory report")
    parser.add_argument("--compare-icons", nargs=2, type=Path, metavar=("ORIGINAL", "FABRIC"),
                        help="Compare both inventory run directories using Pillow")
    args = parser.parse_args()
    catalog, search, tooltips = read_catalog(args.equipment_report)
    if args.creative_report:
        compare_creative(search, args.creative_report)
    if args.compare_icons:
        compare_icons(catalog, *args.compare_icons)
    if args.creative_report or args.compare_icons:
        raise SystemExit(0)
    template = OUTPUT / "epic-knights-equipment-presentation.txt"
    warnings, = (line for line in template.read_text(encoding="utf-8").splitlines()
                 if line.startswith("client assert_render_diagnostics "))
    for name, lines in (("registry", probes(catalog)), ("inventory", inventory(catalog, tooltips)),
                        ("original-inventory", inventory(catalog, tooltips, warnings))):
        destination = OUTPUT / f"epic-knights-{name}.txt"
        destination.write_text("\n".join(lines) + "\n", encoding="utf-8")
        print("Wrote", destination)
