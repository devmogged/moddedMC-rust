"""Read fixed inventory geometry from a bounded container constructor. No mod code runs."""

import json
import re
from pathlib import Path

import port_menu_grids
from port_jar import decode, identifier, safe_path
from port_screen_art import texture
from port_table import Table, Value, require

INVENTORY = "net/minecraft/world/entity/player/Inventory"
MENU = "net/minecraft/world/inventory/AbstractContainerMenu"
SLOT = "net/minecraft/world/inventory/Slot"
DATA = "net/minecraft/world/inventory/DataSlot"
MENU_TYPE = "net/minecraft/world/inventory/MenuType"
LEVEL = "net/minecraft/world/level/Level"
BLOCK_ENTITY = ("INVOKEVIRTUAL", LEVEL, "getBlockEntity",
                "(Lnet/minecraft/core/BlockPos;)Lnet/minecraft/world/level/block/entity/BlockEntity;")
HANDLERS = {f"net/{mod}/items/SlotItemHandler": f"net/{mod}/items/IItemHandler"
            for mod in ("neoforged/neoforge", "minecraftforge")}
HANDLERS[SLOT] = "net/minecraft/world/Container"
HOLDER = "net/neoforged/neoforge/registries/DeferredHolder"
ID = ("INVOKESTATIC", "net/minecraft/resources/Identifier", "fromNamespaceAndPath",
      "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;")


def rules(panels):
    if not isinstance(panels, dict) or len(panels) > 64:
        raise ValueError("expected up to 64 container layouts")
    for key, rule in panels.items():
        namespace, _, name = key.partition(":")
        owners = {"menu", "screen"}
        if isinstance(rule, dict) and "ghost" in rule:
            owners.update(("ghost", "inventory"))
        if isinstance(rule, dict) and "widget" in rule:
            owners.add("widget")
        if (not identifier(namespace) or not identifier(name) or not isinstance(rule, dict)
                or set(rule) - {"fixed", "buttons"} != owners | {"rows", "slots"}
                or not all(isinstance(rule[k], str) and re.fullmatch(r"[\w$]+(?:/[\w$]+)*", rule[k])
                           for k in owners)
                or type(rule["rows"]) is not int or not 1 <= rule["rows"] <= 6
                or not isinstance(rule["slots"], list) or not 1 <= len(rule["slots"]) <= 54
                or not all(type(i) is int and 0 <= i < rule["rows"] * 9 for i in rule["slots"])
                or len(set(rule["slots"])) != len(rule["slots"])):
            raise ValueError(f"{key}: expected a menu, a screen and distinct native slot indices")
        fixed, buttons = rule.get("fixed", []), rule.get("buttons", {})
        if (not isinstance(fixed, list) or len(fixed) > 54
                or any(not isinstance(v, list) or len(v) != 3 or not all(type(i) is int for i in v) for v in fixed)
                or not isinstance(buttons, dict) or len(buttons) > 54 or ("widget" in rule) != bool(buttons)
                or not all(isinstance(field, str) and re.fullmatch(r"[\w$]{1,128}", field) for field in buttons)):
            raise ValueError(f"{key}: expected fixed slot triples and named buttons")
        used = rule["slots"] + [v[0] for v in fixed] + list(buttons.values())
        if not all(type(i) is int and 0 <= i < rule["rows"] * 9 for i in used) or len(set(used)) != len(used):
            raise ValueError(f"{key}: conflicting native slot or button")
    return panels


def constructor(methods, owner):
    choices = [key for key in methods if key[:2] == (owner, "<init>")]
    if len(choices) != 1:
        raise ValueError(f"{owner}: expected one container constructor")
    return choices[0]


def arguments(signature):
    params = re.findall(r"L[^;]+;|I", signature.partition(")")[0])
    require(signature == "(" + "".join(params) + ")V" and params.count(f"L{INVENTORY};") == 1)
    return params


def forwarded(methods, owner, child, parent):
    """A subclass may restrict placement, but must forward the same index and coordinates."""
    desc = f"(L{HANDLERS[parent]};III)V"
    if child == parent:
        return desc
    key = constructor(methods, child)
    args = key[2]
    prefix = [("INSTANCE",)]
    if args == f"(L{owner};" + desc[1:]:
        prefix.extend([("LOAD", "1"), ("DUP",),
                       ("INVOKESTATIC", "java/util/Objects", "requireNonNull", "(Ljava/lang/Object;)Ljava/lang/Object;"),
                       ("POP",), ("POP",)])
        indices = (0, 2, 3, 4, 5)
    else:
        require(args == desc)
        indices = range(5)
    expected = prefix + [("LOAD", str(n)) for n in indices] + [
        ("INVOKESPECIAL", parent, "<init>", desc), ("RETURN",)]
    if methods[key] != expected:
        raise ValueError(f"{child}: slot constructor changes the forwarded geometry")
    return args


class Slots(Table):
    """Only slot coordinates and induction variables may supply integers."""

    def __init__(self, methods, owner):
        super().__init__({k: v for k, v in methods.items() if k[0] == owner or k[0].startswith(owner + "$")})
        self.owner = owner
        self.entries = []
        self.player = Value(INVENTORY)
        self.steps = 20_000
        self.tile = None
        self.menu = Value(owner)

    def initialize(self, owner):
        # A global value can only be an opaque registry holder, never a coordinate.
        pass

    def constant(self, key):
        require(key[2] == f"L{HOLDER};")
        return Value(HOLDER)

    def resolve(self, mode, key, args):
        owner, name, desc = key
        if mode == "INVOKEVIRTUAL" and key == (HOLDER, "get", "()Ljava/lang/Object;"):
            return Value(MENU_TYPE)
        if mode == "INVOKESPECIAL" and key == (MENU, "<init>", f"(L{MENU_TYPE};I)V") and args[0] is self.menu:
            return
        if (mode, *key) == BLOCK_ENTITY and self.tile:
            return Value(self.tile)
        if mode == "INVOKEVIRTUAL" and owner == self.tile and name.startswith("get") and any(
                desc == f"()L{kind};" for kind in (*HANDLERS.values(),
                "net/neoforged/neoforge/items/ItemStackHandler", "net/minecraftforge/items/ItemStackHandler")):
            return Value(desc[3:-1])
        if mode == "INVOKESPECIAL" and name == "<init>":
            parent = self.parents.get(owner, owner)
            require(args[0].kind == owner)
            if parent == DATA:
                require(desc == f"(L{self.owner};)V" and args[1] is self.menu)
                return
            if parent in HANDLERS and desc == forwarded(self.methods, self.owner, owner, parent):
                index, x, y = args[-3:]
                require(all(type(n) is int and 0 <= n <= 511 for n in (index, x, y)))
                args[0].data = (args[-4] is self.player, index, x, y)
                return
        if mode == "INVOKEVIRTUAL" and owner in (self.owner, MENU) and args[0] is self.menu:
            if name == "addSlot" and desc == f"(L{SLOT};)L{SLOT};":
                require(args[1].data is not None and len(self.entries) < 90)
                self.entries.append(args[1].data)
                return args[1]
            if name == "addDataSlot" and desc == f"(L{DATA};)L{DATA};":
                require(self.parents.get(args[1].kind) == DATA)
                return args[1]
        raise ValueError(f"{self.owner}: unsupported container call {owner}.{name}{desc}")

    def read(self):
        key = constructor(self.methods, self.owner)
        body = self.methods[key]
        require(self.parents.get(self.owner) == MENU and body and body[0] == ("INSTANCE",))
        require(not any(k[1] == "addSlot" and k[0] == self.owner for k in self.methods))
        for i, op in enumerate(body):
            if op == BLOCK_ENTITY:
                require(self.tile is None and i + 1 < len(body) and body[i + 1][0] == "CHECKCAST")
                self.tile = body[i + 1][1]
            if op[0] in ("IFNULL", "IFNONNULL", "IF_ACMPEQ", "IF_ACMPNE"):
                raise ValueError(f"{self.owner}: conditional container geometry")
        params = arguments(key[2])
        # Window IDs and world-dependent arguments must never drive slot positions.
        args = [self.player if p == f"L{INVENTORY};" else Value(p[1:-1] if p != "I" else "?") for p in params]
        self.method(key, [self.menu, *args])
        return self.entries

    def shared_inventory(self, methods, menu):
        """Read just the player inventory helper. Custom menu slots remain separately reviewed."""
        desc = f"(L{INVENTORY};)V"
        ctor = constructor(methods, menu)
        init = methods[ctor]
        player_arg = str(1 + arguments(ctor[2]).index(f"L{INVENTORY};"))
        require((menu, "<type>", self.owner) in methods and self.parents.get(self.owner) == MENU)
        require(len(init) >= 5 and init[-4:-2] == [("LOAD", "0"), ("LOAD", player_arg)]
                and init[-2][:2] == ("INVOKEVIRTUAL", menu) and init[-2][3] == desc
                and init[-1] == ("RETURN",) and init.count(init[-2]) == 1
                and ("STORE", player_arg) not in init)
        # A failed tile-type check may abort construction before a usable view exists.
        for i, op in enumerate(init[:-1]):
            if op == ("RETURN",):
                require(i >= 2 and init[i-2][0] == "INSTANCEOF" and init[i-1] == ("IFNE", str(i)))
        # A loop over auxiliary slots may exit at the first load, never skip the helper.
        port_menu_grids.region(init, len(init) - 3, len(init) - 1)
        method = init[-2][2]
        require((menu, method, desc) not in methods and not any(
            k[1] == "addSlot" and k[0] in (menu, self.owner) for k in methods))
        body = self.methods.get((self.owner, method, desc), [])
        require(body and body[0] == ("INSTANCE",) and body[-1] == ("RETURN",))
        # Some base menus first save the player and its level. Neither is a coordinate.
        start = 1
        player = "net/minecraft/world/entity/player/Player"
        if len(body) >= 10 and body[3] == ("GETFIELD", INVENTORY, "player", f"L{player};"):
            require(body[1:3] == [("LOAD", "0"), ("LOAD", "1")]
                    and body[4][:2] == ("PUTFIELD", self.owner) and body[4][3] == f"L{player};"
                    and body[5:8] == [("LOAD", "0"), ("LOAD", "0"), ("GETFIELD", *body[4][1:])]
                    and body[8] == ("INVOKEVIRTUAL", player, "level", f"()L{LEVEL};")
                    and body[9][:2] == ("PUTFIELD", self.owner) and body[9][3] == f"L{LEVEL};")
            start = 10
        key = self.owner, method, desc
        self.methods[key] = port_menu_grids.region(body, start, len(body) - 1)
        self.method(key, [self.menu, self.player])
        return self.entries


def layout(methods, key, rule, size, textures):
    namespace = key.partition(":")[0]
    screen = constructor(methods, rule["screen"])
    body = methods[screen]
    init = body[6:11] if len(body) > 5 and body[5][0] == "INVOKESPECIAL" else body[8:13]
    if (not screen[2].startswith(f"(L{rule['menu']};") or len(init) != 5
            or init[:2] != [("LOAD", "0"), ("STRING", namespace)] or init[2][0] != "STRING"
            or init[3] != ID or body.count(ID) != 1
            or init[4][:2] != ("PUTFIELD", rule["screen"]) or init[4][3] != "Lnet/minecraft/resources/Identifier;"
            or body.count(init[4]) != 1):
        raise ValueError(f"{key}: expected one owned screen texture")
    background = init[2][1]
    art = texture(namespace, background)
    width, height = size
    tw, th = textures.get(art, (0, 0))
    if not width <= tw <= 4096 or not height <= th <= 4096:
        raise ValueError(f"{key}: missing or undersized {art}")
    if "ghost" in rule:
        entries = port_menu_grids.samples(methods, rule)
        entries += Slots(methods, rule["inventory"]).shared_inventory(methods, rule["menu"])
    else:
        entries = Slots(methods, rule["menu"]).read()
    count = len(rule["slots"])
    if len(entries) != count + 36 or any(p or i != n for n, (p, i, _, _) in enumerate(entries[:count])):
        raise ValueError(f"{key}: review container slot count or order")
    _, _, left, top = entries[count]
    hotbar = entries[-9][3]
    standard = [(True, 9+n, left+n%9*18, top+n//9*18) for n in range(27)]
    standard.extend((True, n, left+n*18, hotbar) for n in range(9))
    if entries[count:] != standard:
        raise ValueError(f"{key}: nonstandard player inventory arrangement")
    fixed = rule.get("fixed", [])
    entries.extend((False, i, x, y) for i, x, y in fixed)
    for n, (_, _, x, y) in enumerate(entries):
        if min(x, y) < 0 or x + 16 > width or y + 16 > height or any(
                abs(x-xx) < 16 and abs(y-yy) < 16 for _, _, xx, yy in entries[:n]):
            raise ValueError(f"{key}: overlapping or out-of-bounds slot {n}")
    panel = dict(width=width, height=height, texture=background, textureWidth=tw, textureHeight=th,
                 containerSlots=rule["rows"] * 9, inventory=dict(x=left, y=top, hotbarY=hotbar),
                 slots=[dict(index=i, x=x, y=y) for i, (_, _, x, y) in zip(rule["slots"], entries[:count], strict=True)])
    panel["slots"].extend(dict(index=i, x=x, y=y) for i, x, y in fixed)
    if "widget" in rule:
        panel["buttons"] = port_menu_grids.buttons(methods, rule, width, height)
    return panel


def check(port, panels):
    for key, expected in panels.items():
        ns, _, name = key.partition(":")
        path = safe_path(Path(port) / "resources/assets" / ns / "moddedmc/screens.json")
        catalog = decode(path.read_bytes(), path)[0]
        actual = catalog.get(name) if isinstance(catalog, dict) else None
        if not isinstance(actual, dict) or not isinstance(actual.get("slots"), list):
            raise ValueError(f"{key}: missing native screen slots")
        # Ignore hand-authored artwork and tooltips. Distinguish JSON booleans from integers.
        geometry = {k: actual.get(k) for k in expected}
        geometry["slots"] = [{k: p.get(k) for k in ("index", "x", "y")}
                             for p in actual["slots"] if isinstance(p, dict)]
        if "buttons" in expected:
            if not isinstance(actual.get("buttons"), list) or not all(isinstance(b, dict) for b in actual["buttons"]):
                raise ValueError(f"{key}: missing native screen buttons")
            geometry["buttons"] = [{k: b.get(k) for k in ("slot", "x", "y", "width", "height")}
                                   for b in actual["buttons"]]
        if (len(geometry["slots"]) != len(actual["slots"])
                or json.dumps(geometry, sort_keys=True) != json.dumps(expected, sort_keys=True)):
            raise ValueError(f"{key}: review native screen geometry with --emit-menus")
