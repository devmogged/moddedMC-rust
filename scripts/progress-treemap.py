"""Draws docs/progress.svg: one tile per port, sized by Rust lines in its crate, colored by
its status in docs/BACKLOG.md. Run from the repo root: python scripts/progress-treemap.py"""
import re
from html import escape
from pathlib import Path

# BACKLOG row name -> crate under mods/ (None: no crate yet).
CRATES = {
    "Alex's Caves": None, "Alex's Mobs": "alexs-mobs", "Chunky": "chunky", "Corpse": "corpse",
    "Create More Recipes": "create-more-recipes", "Create": "create",
    "Create: New Age": "create-new-age", "Create: Central Kitchen": "create-central-kitchen",
    "Create: Copper and Zinc": "create-copper-zinc",
    "Create: Enchantment Industry": "create-enchantment-industry",
    "Create Recycle Everything": "create-recycle", "Create: Ultimate Factory": "create-ultimate-factory",
    "Create Crafts & Additions": "createaddition", "Easy Villagers": "easy-villagers",
    "Epic Knights": "epic-knights", "Explorer's Compass": "compasses", "Farmer's Delight": "farmersdelight",
    "L_Ender's Cataclysm": None, "Legendary Monsters": "legendary-monsters", "Lootr": "lootr",
    "Musket Mod": "musketmod", "Nature's Compass": "compasses", "Polymorph": "polymorph", "Quark": "quark",
    "Recruits": "recruits", "Refined Storage": "refinedstorage", "Siege Weapons": "siege-weapons",
    "Simple Storage Network": None, "Small Ships": "small-ships",
    "Sophisticated Backpacks": "sophisticated-backpacks", "Sophisticated Storage": None,
    "Steam 'n' Rails": None, "Waystones": None, "Saints Dragons": "saints-dragons",
}
COLORS = {"done": "#2f9e44", "doing": "#e8890c", "todo": "#868e96"}
W, H, FLOOR = 960, 540, 1500  # FLOOR: lines a crate-less or tiny port is drawn as, so it stays visible


def ports():
    text = Path("docs/BACKLOG.md").read_text(encoding="utf-8")
    rows = {m[1].strip(): m[2].strip().split()[0] for m in re.finditer(r"^\|([^|]+)\|[^|]+\|([^|]+)\|", text, re.M)}
    m = re.search(r"^Saints Dragons \(.*?\): [^,]+, (\w+)", text, re.M)  # listed below the table
    rows["Saints Dragons"] = m[1]
    out, seen = [], set()
    for name, crate in CRATES.items():
        status = rows[name]
        assert status in COLORS, (name, status)
        if crate and crate in seen:  # both compasses share one crate: one tile
            continue
        seen.add(crate)
        if crate == "compasses":
            name = "Explorer's & Nature's Compass"
        lines = sum(len(p.read_text(encoding="utf-8").splitlines()) for p in Path("mods", crate).rglob("*.rs")) if crate else 0
        out.append((name, status, lines))
    missing = {p.name for p in Path("mods").iterdir() if p.is_dir()} - set(CRATES.values()) - {"counter", "wayshrine"}
    assert not missing, f"add these crates to CRATES: {missing}"
    return sorted(out, key=lambda p: -max(p[2], FLOOR))


def squarify(items, x, y, w, h):
    """Squarified treemap: yields (item, x, y, w, h) for items sorted by weight, descending."""
    total = sum(max(i[2], FLOOR) for i in items)
    scale = w * h / total
    rest = [(i, max(i[2], FLOOR) * scale) for i in items]
    while rest:
        side = min(w, h)
        row, worst = [], float("inf")
        while rest:
            cand = row + [rest[0]]
            s = sum(a for _, a in cand)
            r = max(max(side * side * a / (s * s), s * s / (side * side * a)) for _, a in cand)
            if r > worst:
                break
            row, worst = cand, r
            rest.pop(0)
        s = sum(a for _, a in row)
        thick = s / side
        pos = 0.0
        for item, a in row:
            length = a / thick
            # the row runs along the short side: a column when the space is wide, a row when tall
            yield (item, x, y + pos, thick, length) if w >= h else (item, x + pos, y, length, thick)
            pos += length
        if w >= h:
            x, w = x + thick, w - thick
        else:
            y, h = y + thick, h - thick
    assert w > -1e-6 and h > -1e-6, (w, h)


def svg(items):
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H + 34}" font-family="system-ui, sans-serif">']
    for (name, status, lines), x, y, w, h in squarify(items, 0, 0, W, H):
        label = f"{lines:,} lines" if lines else "no crate yet"
        out.append(f'<g><title>{escape(name)}: {status}, {label}</title>'
                   f'<rect x="{x + 1:.1f}" y="{y + 1:.1f}" width="{w - 2:.1f}" height="{h - 2:.1f}" rx="4" fill="{COLORS[status]}"/>')
        size = 14 if w > 150 and h > 50 else 10
        if w > 48 and h > 24:
            out.append(f'<text x="{x + 6:.1f}" y="{y + 6 + size:.1f}" font-size="{size}" fill="#fff" font-weight="600">'
                       f'{escape(name if len(name) * size * 0.55 < w - 10 else name[: max(3, int((w - 10) / (size * 0.55)) - 1)] + "…")}</text>')
            if h > 2 * size + 14:
                out.append(f'<text x="{x + 6:.1f}" y="{y + 10 + 2 * size:.1f}" font-size="{size - 2}" fill="#fff" opacity="0.85">{label}</text>')
        out.append("</g>")
    for i, (status, text) in enumerate([("done", "Done"), ("doing", "In progress"), ("todo", "Not started")]):
        x = i * 150
        out.append(f'<rect x="{x}" y="{H + 12}" width="14" height="14" rx="3" fill="{COLORS[status]}"/>'
                   f'<text x="{x + 20}" y="{H + 24}" font-size="13" fill="#868e96">{text}</text>')
    out.append(f'<text x="{W}" y="{H + 24}" font-size="13" fill="#868e96" text-anchor="end">Tile size: Rust lines in the port</text></svg>')
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    items = ports()
    Path("docs/progress.svg").write_text(svg(items), encoding="utf-8")
    print(f"{len(items)} ports: " + ", ".join(f"{s} {sum(1 for i in items if i[1] == s)}" for s in COLORS))
