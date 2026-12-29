"""Find native GUI textures and build reviewed tiled backgrounds for local use."""

import io
import re
import struct
import zipfile

from port_jar import decode, identifier, safe_path


def required_screens(lines):
    """Only explicit fixture requirements block packaged-only trials."""
    screens = []
    for raw in lines:
        line = raw.strip()
        if not re.match(r"^#\s*pack-screen\s*:", line):
            continue
        match = re.fullmatch(r"# pack-screen: ([a-z0-9_.-]+):([a-z0-9_./-]+)", line)
        if not match or not identifier(match[1]):
            raise ValueError("expected # pack-screen: namespace:layout")
        screens.append(match.groups())
    return screens


def check_screens(screens, packages):
    """PackScreen falls back to a vanilla container if any required texture is absent."""
    if not screens:
        return
    catalogs = {}
    files = set()
    wanted = {f"assets/{ns}/moddedmc/screens.json" for ns, _ in screens}
    for path in packages:
        with zipfile.ZipFile(safe_path(path)) as archive:
            for entry in archive.infolist():
                if entry.is_dir() or not entry.file_size:
                    continue
                name = entry.filename
                files.add(name)
                if name in wanted:
                    if name in catalogs or entry.file_size > 256 * 1024:
                        raise ValueError(f"ambiguous or oversized pack screen catalog {name}")
                    catalogs[name] = decode(archive.read(entry), name)[0]
    for ns, key in screens:
        catalog = catalogs.get(f"assets/{ns}/moddedmc/screens.json")
        screen = catalog.get(key) if isinstance(catalog, dict) else None
        if not isinstance(screen, dict) or not isinstance(screen.get("atlases", {}), dict):
            raise ValueError(f"missing or invalid pack screen {ns}:{key}")
        layers = [screen, *screen.get("atlases", {}).values()]
        if not all(isinstance(layer, dict) for layer in layers):
            raise ValueError(f"invalid pack screen atlas {ns}:{key}")
        missing = sorted({texture(ns, layer.get("texture")) for layer in layers} - files)
        if missing:
            raise ValueError(f"pack screen {ns}:{key} missing {', '.join(missing[:3])}. "
                             "Supply the exact packaged art or inspect locally with --verify-client --release-art.")


def texture(namespace, path):
    if (not isinstance(path, str) or not re.fullmatch(r"textures/[a-z0-9_./-]+\.png", path)
            or not all(identifier(part) for part in [namespace, *path.split("/")])):
        raise ValueError(f"invalid screen texture {path!r}")
    return f"assets/{namespace}/{path}"


def roots(resources, read, *, observe=None):
    targets = {}
    for path in sorted((resources / "assets").glob("*/moddedmc/*.json")):
        if path.name not in {"screens.json", "local_client_assets.json"}:
            continue
        ns = path.parent.parent.name
        name = path.relative_to(resources).as_posix()
        catalog = decode(read(name, definition=True), name)[0]
        if not isinstance(catalog, dict):
            raise ValueError(f"invalid screen manifest {name}")
        if path.name == "local_client_assets.json":
            files = catalog.get("textures", [])
            if not isinstance(files, list) or not all(isinstance(p, str) for p in files):
                raise ValueError(f"invalid textures in {name}")
            for file in files:
                if file.startswith("textures/gui/"):
                    targets[texture(ns, file)] = name
            continue
        for key, screen in catalog.items():
            if not isinstance(screen, dict) or not isinstance(screen.get("atlases", {}), dict):
                raise ValueError(f"invalid screen {name} {key}")
            if "texture" in screen:
                targets[texture(ns, screen["texture"])] = f"{name} {key}"
            for atlas in screen.get("atlases", {}).values():
                if not isinstance(atlas, dict) or "texture" not in atlas:
                    raise ValueError(f"invalid atlas in {name} {key}")
                targets[texture(ns, atlas["texture"])] = f"{name} {key}"
    rules = safe_path(resources.parent / "screen-art.json")
    raw = rules.read_bytes() if rules.exists() else None
    if observe is not None:
        observe(rules, None, raw)
    recipes = decode(raw, rules)[0] if raw is not None else {}
    if not isinstance(recipes, dict) or not recipes.keys() <= targets.keys() or len(recipes) > 32:
        raise ValueError(f"{rules}: expected declared screen texture targets")
    return targets, recipes


def pair(values, low):
    if not isinstance(values, list) or len(values) != 2 or any(type(x) is not int or not low <= x <= 1024 for x in values):
        raise ValueError("invalid screen coordinates")
    return values


def png_size(name, raw):
    if len(raw) < 24 or not raw.startswith(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"):
        raise ValueError(f"invalid PNG {name}")
    return struct.unpack_from(">II", raw, 16)


def compose(target, recipe, read):
    # Decode only the selected, size-bounded sprites. No source atlas is shipped by implication.
    if not isinstance(recipe, dict) or recipe.keys() != {"size", "layers"}:
        raise ValueError("expected screen size and layers")
    width, height = pair(recipe["size"], 1)
    layers = recipe["layers"]
    if not isinstance(layers, list) or not 1 <= len(layers) <= 64:
        raise ValueError("expected 1..64 screen layers")
    try:
        from PIL import Image
    except ImportError as error:
        raise ValueError("composing screen layers requires Pillow") from error
    canvas = Image.new("RGBA", (width, height))
    budget = 16 << 20
    for layer in layers:
        if not isinstance(layer, dict) or layer.keys() - {"source", "size", "at", "rows"}:
            raise ValueError("invalid screen layer")
        name = texture(target.split("/")[1], layer.get("source"))
        w, h = pair(layer.get("size"), 1)
        x, y = pair(layer.get("at"), 0)
        rows = layer.get("rows", 1)
        if type(rows) is not int or not 1 <= rows <= 64 or x + w > width or y + rows * h > height:
            raise ValueError(f"{name}: screen layer outside canvas")
        raw = read(name, stage=False)
        sw, sh = png_size(name, raw)
        budget -= sw * sh + rows * w * h
        if not w <= sw <= 4096 or not h <= sh <= 4096 or budget < 0:
            raise ValueError(f"{name}: source size outside screen limits")
        with Image.open(io.BytesIO(raw), formats=["PNG"]) as image:
            if image.size != (sw, sh) or image.is_animated:
                raise ValueError(f"unsupported screen sprite {name}")
            sprite = image.crop((0, 0, w, h)).convert("RGBA")
            for row in range(rows):
                canvas.alpha_composite(sprite, (x, y + row * h))
    output = io.BytesIO()
    canvas.save(output, "PNG")
    return output.getvalue()
