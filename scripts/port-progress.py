"""Draws docs/progress.svg: how much of each original mod the Rust port has.

For each port it downloads the original release from Modrinth (cached in cache/port-jars/), lists the
blocks, items and mobs the original adds (from its en_us lang file), and counts how many of them the
crate in mods/ registers. Add-ons that only add recipes are counted by recipe files instead. Status
(done / in progress / not started) comes from docs/BACKLOG.md.

This measures content, not behaviour: a port can register every block and still lack mechanics.
Run from the repo root: python scripts/port-progress.py [out.svg]   (default target/progress.svg)
CI (.github/workflows/progress.yml) redraws it on every push to main and publishes it to the
progress-chart branch, which the README shows.
"""
import json
import re
import subprocess
import sys
import zipfile
from html import escape
from pathlib import Path
from tempfile import TemporaryDirectory

# BACKLOG name, Modrinth slug (None when not on Modrinth),
# release number or Modrinth version ID from docs/BUJA.md (None: latest), mod id, crate
PORTS = [
    ("Alex's Caves", "alexs-caves", "2.0.2", "alexscaves", "alexscaves"),
    ("Alex's Mobs", "alexs-mobs", "1.22.9", "alexsmobs", "alexs-mobs"),
    ("Chunky", "chunky", "1.5.66", "chunky", "chunky"),
    ("Corpse", "corpse", "neoforge-1.1.22+26.3", "corpse", "corpse"),
    ("Create", "create", "6.0.10+mc1.21.1", "create", "create"),
    ("Create More Recipes", None, None, "cmr", "create-more-recipes"),
    ("Create: New Age", "create-new-age", "1.2.0+mc1.21.1", "create_new_age", "create-new-age"),
    ("Create: Central Kitchen", "create-central-kitchen", "2.6.2b", "create_central_kitchen", "create-central-kitchen"),
    ("Create: Copper and Zinc", "create-copper-zinc", "2.0.0", "create_copper_and_zinc", "create-copper-zinc"),
    ("Create: Enchantment Industry", "create-enchantment-industry", "1.4.1", "create_enchantment_industry", "create-enchantment-industry"),
    ("Create Recycle Everything", None, None, "create_crush_everything", "create-recycle"),
    ("Create: Ultimate Factory", "create-ultimate-factory", "2.2.4", "create_ultimate_factory", "create-ultimate-factory"),
    ("Create Crafts & Additions", "createaddition", "neoforge-1.21.1-1.7.2", "createaddition", "createaddition"),
    ("Easy Villagers", "easy-villagers", "neoforge-1.1.49+26.3", "easy_villagers", "easy-villagers"),
    ("Epic Knights", "epic-knights-shields-armor-and-weapons", "10.18", "magistuarmory", "epic-knights"),
    ("Explorer's Compass", "explorers-compass", "26.3-3.3.2-neoforge", "explorerscompass", "compasses"),
    ("Farmer's Delight", "farmers-delight", "1.21.1-1.3.4", "farmersdelight", "farmersdelight"),
    ("L_Ender's Cataclysm", "l_enders-cataclysm", "3.33", "cataclysm", None),
    ("Legendary Monsters", "legendary-monsters", "2.2.4", "legendary_monsters", "legendary-monsters"),
    ("Lootr", "lootr", "1.24.41.124", "lootr", "lootr"),
    ("Musket Mod", "musket-mod", "1.5.4", "musketmod", "musketmod"),
    ("Nature's Compass", "natures-compass", "26.3-3.3.1-neoforge", "naturescompass", "compasses"),
    ("Polymorph", "polymorph", "1.1.0+1.21.1", "polymorph", "polymorph"),
    ("Quark", "quark", "4.1-489", "quark", "quark"),
    ("Recruits", "villager-recruits", "1.15.2", "recruits", "recruits"),
    ("Refined Storage", "refined-storage", "kRu67Bk2", "refinedstorage", "refinedstorage"),
    ("Siege Weapons", "siegeweapons", "0.2.5", "siegeweapons", "siege-weapons"),
    ("Simple Storage Network", "simple-storage-network", "26.1.2-1.13.2", "storagenetwork", "storagenetwork"),
    ("Small Ships", "small-ships", "2.0.2-fabric-1.20.1", "smallships", "small-ships"),
    ("Sophisticated Backpacks", "sophisticated-backpacks", None, "sophisticatedbackpacks", "sophisticated-backpacks"),
    ("Sophisticated Storage", "sophisticated-storage", "26.3-1.5.137.2257", "sophisticatedstorage", "sophisticated-storage"),
    ("Steam 'n' Rails", "create-steam-n-rails", "1.7.3+forge-mc1.20.1", "railways", "railways"),
    ("Waystones", "waystones", "26.3.0.3+neoforge-26.3", "waystones", None),
    ("Saints Dragons", "saints-dragons", "0.9.88", "saintsdragons", "saints-dragons"),
]
JARS = Path("cache/port-jars")

# The pinned releases retain translations that do not name their own registry entries.
NON_REGISTRY_TRANSLATIONS = {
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
    # This is the formatted display name of corpse, not a separate entity type.
    "corpse": {("entity", "corpse_of")},
    # VillagerItem chooses this display name when its stored villager is a baby.
    "easy_villagers": {("item", "baby_villager")},
    # This legacy translation has no ModItems entry.
    "farmersdelight": {("item", "earthworm")},
    # The actual registered item is musket_upgrade_smithing_template.
    "musketmod": {("item", "musket_upgrade")},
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


def jar_for(slug, version):
    def get(url):
        with TemporaryDirectory() as directory:
            output = Path(directory, "download")
            subprocess.run([
                "curl", "--ipv4", "--fail", "--silent", "--show-error", "--location",
                "--connect-timeout", "15", "--max-time", "180",
                "--retry", "2", "--retry-all-errors", "--user-agent", "moddedmc-port-progress",
                "--output", str(output), url,
            ], check=True)
            return output.read_bytes()

    versions = json.loads(get(f"https://api.modrinth.com/v2/project/{slug}/version"))
    v = next((v for v in versions if version in (v["id"], v["version_number"])), versions[0])
    f = next((f for f in v["files"] if f["primary"]), v["files"][0])
    path = JARS / f["filename"]
    if not path.exists():
        JARS.mkdir(parents=True, exist_ok=True)
        path.write_bytes(get(f["url"]))
    return path


def original(jar, ns):
    """The original's content as {(kind, name)}: blocks, items and mobs, else its recipe files."""
    if ns == "legendary_monsters":
        # ModBlocks, ModItems and ModEntities in 2.2.4 define the registry.
        # en_us also contains tooltip aliases and omits unlocalized effects.
        catalog = Path("mods/legendary-monsters/catalog/registries-2.2.4.json")
        return {(kind, name) for kind, names in json.loads(catalog.read_text(encoding="utf-8")).items() for name in names}
    z = zipfile.ZipFile(jar)
    keys = set()
    for n in z.namelist():
        if n == f"assets/{ns}/lang/en_us.json":
            for k in json.loads(z.read(n).decode("utf-8-sig")):
                if m := re.fullmatch(rf"(block|item|entity)\.{ns}\.([a-z0-9_/]+)", k):
                    keys.add((m[1], m[2]))
    # Refined Storage builds color names from a shared translation at runtime.
    if ns == "refinedstorage":
        keys.update(("block", m[1]) for n in z.namelist()
                    if (m := re.fullmatch(r"assets/refinedstorage/blockstates/([a-z0-9_/]+)\.json", n)))
    if not keys:
        keys = {("recipe", m[1]) for n in z.namelist() if (m := re.fullmatch(rf"data/{ns}/recipes?/(.+)\.json", n))}
    return keys - NON_REGISTRY_TRANSLATIONS.get(ns, set())


def port_has(crate):
    """Whether the crate's Rust source names an id, directly or through an id format string."""
    root = Path("mods", crate)
    sources = [p.read_text(encoding="utf-8", errors="ignore") for p in root.rglob("*.rs")]
    src = "\n".join(sources)
    recipes = {re.sub(r"^.*/recipes?/|\.json$", "", p.as_posix()) for p in root.glob("resources/data/*/recipe*/**/*.json")}
    tokens = set(re.findall(r"[a-z0-9_]+", src))
    ids = set(re.findall(r'\bid:\s*"([a-z0-9_]+)"', src))  # catalog entries

    generated_blocks = set()
    if crate == "railways":
        # palettes::register crosses these tuples and leaves the default color unprefixed.
        palette = (root / "src/palettes.rs").read_text(encoding="utf-8")
        colors = palette.split("const COLORS:", 1)[1].split("];", 1)[0]
        styles = palette.split("const STYLES:", 1)[1].split("];", 1)[0]
        for color, label in re.findall(r'\(\s*"([a-z0-9_]+)",\s*"([^"]*)"', colors):
            for style in re.findall(r'\(\s*"([a-z0-9_]+)"', styles):
                generated_blocks.add(f"{color}_{style}" if label else style)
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
        return ((kind == "block" and name in generated_blocks) or name in tokens
                or any(fits(name, p, tokens if own else ids) for p, own in pats))

    return has


def statuses():
    text = Path("docs/BACKLOG.md").read_text(encoding="utf-8")
    # The status cell is prose ("doing (#34)", "in progress"): anything not done or todo is doing.
    rows = {m[1].strip(): next((s for s in ("done", "todo") if m[2].strip().startswith(s)), "doing") for m in re.finditer(r"^\|([^|]+)\|[^|]+\|([^|]+)\|", text, re.M)}
    rows["Saints Dragons"] = re.search(r"^Saints Dragons \(.*?\): [^,]+, (\w+)", text, re.M)[1]
    return rows


def measure():
    status = statuses()
    out = []
    for name, slug, version, ns, crate in PORTS:
        st = status[name]
        assert st in ("done", "doing", "todo"), (name, st)
        if not slug:
            out.append((name, st, None, None, ""))
            continue
        keys = original(jar_for(slug, version), ns)
        has = port_has(crate) if crate else (lambda *_: False)
        done = sum(1 for k in keys if has(*k))
        unit = " recipes" if keys and all(k[0] == "recipe" for k in keys) else ""
        out.append((name, st, done, len(keys), unit))
    missing = {p.name for p in Path("mods").iterdir() if p.is_dir()} - {p[4] for p in PORTS} - {"counter", "wayshrine"}
    assert not missing, f"add these crates to PORTS: {missing}"
    return out


COLORS = {"done": "#2f9e44", "doing": "#e8890c", "todo": "#868e96"}
ROW, NAME_W, BAR_W, W = 26, 230, 440, 980


def pct(p):
    return p[2] / p[3] if p[3] else float(p[1] == "done")  # nothing to count: full bar only when done


def svg(ports):
    ports = sorted(ports, key=lambda p: (-pct(p), p[0]))
    h = 40 + ROW * len(ports) + 40
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {h}" font-family="system-ui, -apple-system, Segoe UI, sans-serif">',
           "<style>text{fill:#1f2328}.dim{fill:#59636e}.track{fill:#eaeef2}"
           "@media (prefers-color-scheme: dark){text{fill:#e6edf3}.dim{fill:#9198a1}.track{fill:#262c36}}</style>",
           f'<text x="0" y="20" font-size="15" font-weight="600">Blocks, items and mobs of the original mod that the port has</text>']
    for i, p in enumerate(ports):
        name, st, done, total, unit = p
        y = 40 + i * ROW
        f = pct(p)
        label = {"done": "done", "doing": "in progress", "todo": "not started"}[st]
        if done is None:
            note = f"not measured (not on Modrinth) · {label}"
        elif total == 0:
            note = f"nothing to count · {label}"
        else:
            note = f"{f:.0%} · {done:,} of {total:,}{unit} · {label}"
        out.append(f'<text x="{NAME_W - 10}" y="{y + 15}" font-size="13" text-anchor="end">{escape(name)}</text>'
                   f'<rect class="track" x="{NAME_W}" y="{y + 4}" width="{BAR_W}" height="14" rx="3"/>'
                   + (f'<rect x="{NAME_W}" y="{y + 4}" width="{BAR_W * f:.1f}" height="14" rx="3" fill="{COLORS[st]}"/>' if f else "")
                   + f'<text class="dim" x="{NAME_W + BAR_W + 10}" y="{y + 15}" font-size="12">{escape(note)}</text>')
    y = h - 18
    for i, (st, label) in enumerate([("done", "Done"), ("doing", "In progress"), ("todo", "Not started")]):
        out.append(f'<rect x="{NAME_W + i * 120}" y="{y - 11}" width="12" height="12" rx="2" fill="{COLORS[st]}"/>'
                   f'<text class="dim" x="{NAME_W + i * 120 + 18}" y="{y}" font-size="12">{label}</text>')
    out.append("</svg>")
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    ports = measure()
    out = Path(sys.argv[1] if len(sys.argv) > 1 else "target/progress.svg")
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(svg(ports), encoding="utf-8")
    for p in sorted(ports, key=lambda p: -pct(p)):
        print(f"{p[0]:30} {p[1]:6} {p[2]}/{p[3]}")
