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


PLAYER = "net/minecraft/world/entity/player/Player"
CONTAINER = "net/minecraft/world/Container"
CDATA = "net/minecraft/world/inventory/ContainerData"
PHYSICAL = {**{cls: f"(L{bank};III)V" for cls, bank in HANDLERS.items()},
            "net/minecraft/world/inventory/FurnaceResultSlot": f"(L{PLAYER};L{CONTAINER};III)V"}
ADD_SLOT = f"(L{SLOT};)L{SLOT};"


class PhysicalSlots(Table):
    """Follow actual device and player banks, not ordinals in a generic chest.

    A subclass' constructor runs through to the known Slot superclass. Its
    restrictions or extra flags never turn into permission to change an item.
    """
    def __init__(self, methods, concrete, entry, banks):
        super().__init__({k: v for k, v in methods.items() if k[1] != "<clinit>"})
        self.steps, self.cells = 25_000, 2_048
        self.menu, self.player, self.actor = Value(concrete), Value(INVENTORY), Value(PLAYER)
        self.entries = []
        self.paging, self.data = None, Value(CDATA)
        for field in ("f_35978_", "field_7546"):
            self.player.fields[INVENTORY, field, f"L{PLAYER};"] = self.actor
        self.banks = {local: Value(CONTAINER) for local, _, _ in banks}
        require(MENU in self.lineage(concrete) and entry[0] in self.lineage(concrete))
        # Interpreting an allocation-local constructor store does not promise the
        # field stays final in the running game. Only this one call tree is read.
        for (owner, name, _), code in self.methods.items():
            if name == "<init>":
                for op in code:
                    if op[:2] == ("PUTFIELD", owner):
                        self.finals[tuple(op[1:])] = "INSTANCE"

    def initialize(self, owner):
        pass  # Never run static initialization. Registry handles are opaque.

    def constant(self, key):
        for cls in (HOLDER, "net/minecraftforge/registries/RegistryObject"):
            if key[2] == f"L{cls};":
                return Value(cls)
        raise ValueError(f"unresolved menu field {key}")

    def resolve(self, mode, key, args):
        owner, name, desc = key
        target = args[0] if args else None
        if self.paging:
            rows,page = self.paging
            if mode == "INVOKESTATIC" and key == (self.menu.kind,"method_17359",f"(L{CONTAINER};I)V"):
                require(target is self.banks[4] and args[1] == rows*9)
                return
            if mode == "INVOKEINTERFACE":
                if key == (CDATA,"method_17390","(I)I") and target is self.data:
                    require(args[1] in (0,2))
                    return rows if args[1] == 0 else page
                require(key == (CONTAINER,"method_5435",f"(L{PLAYER};)V") and target is self.banks[4]
                        and args[1] is self.actor)
                return
        require(isinstance(target, Value))
        chain = tuple(self.lineage(target.kind))
        if mode == "INVOKESPECIAL" and name == "<init>":
            if owner in PHYSICAL:
                require(owner in chain and desc == PHYSICAL[owner] and target.data is None)
                bank, i, x, y = args[-4:]
                require(bank is self.player or bank in self.banks.values())
                require(all(type(v) is int for v in (i, x, y)) and 0 <= i < (432 if self.paging else 90)
                        and (0 <= x < 512 and 0 <= y < 512 or x == y == -10_000))
                target.data = bank, i, x, y
                return
            if owner == MENU:
                require(target is self.menu and desc == f"(L{MENU_TYPE};I)V")
                return
            require(owner in chain and key in self.methods
                    and (target is self.menu or any(base in PHYSICAL for base in chain)))
            return self.method(key, args)
        require(mode == "INVOKEVIRTUAL")
        if target is self.menu and owner in chain:
            if name in ("addSlot", "m_38897_", "method_7621") and desc == ADD_SLOT:
                require(all((cls, name, desc) not in self.methods for cls in chain)
                        and isinstance(args[1], Value) and args[1].data is not None and len(self.entries) < 90)
                self.entries.append(args[1].data)
                args[1].data = None
                return args[1]
            if name in ("addDataSlots", "m_38884_", "method_17360") and desc == f"(L{CDATA};)V":
                require(all((cls, name, desc) not in self.methods for cls in chain))
                return
            # Follow a real concrete/overridden slot factory, inventory loop or
            # literal offset. External calls and uninitialized fields still fail.
            impl = next((k for cls in chain if (k := (cls, name, desc)) in self.methods), None)
            require(impl is not None and (desc.endswith(f")L{SLOT};") or desc in ("()I", "()V", "(II)V")))
            return self.method(impl, args)
        if target.kind == owner and owner in (HOLDER, "net/minecraftforge/registries/RegistryObject"):
            require(name == "get" and desc == "()Ljava/lang/Object;")
            return Value(MENU_TYPE)
        require(target is self.actor and owner == PLAYER and name in ("level", "m_9236_") and desc == f"()L{LEVEL};")
        return Value(LEVEL)

    def fold(self, method, body, slots):
        # No reference array may alias this short integer coordinate table.
        # The shared evaluator bounds size/iterations and refuses unset cells.
        if any(op[0] in ("ARRAY", "AALOAD", "AASTORE", "NEWARRAY") for op in body):
            raise ValueError("unsupported device array")
        if any(op[0].startswith("IF_ACMP") or op[0] in ("IFNULL", "IFNONNULL") for op in body):
            raise ValueError("conditional device identity")
        mapped = {"INT_ARRAY": "ARRAY", "IASTORE": "AASTORE", "IALOAD": "AALOAD"}
        code = [(mapped.get(op[0], op[0]), *op[1:]) for op in body]
        return super().fold(method, code, slots)

    def inherited_banks(self, owner, entry, tile, content):
        # Follow the backing-holder constructor, not the network constructor.
        # A field named "playerInventory" is no evidence the player supplied it.
        base = self.parents[owner]
        obj, inv = "Ljava/lang/Object;", f"L{INVENTORY};"
        ctor = self.methods.get((base, "<init>", f"(L{MENU_TYPE};I{inv}{obj})V"), [])
        start = [("INSTANCE",),("LOAD","0"),("LOAD","1"),("LOAD","2"),
                 ("INVOKESPECIAL",MENU,"<init>",f"(L{MENU_TYPE};I)V"),("LOAD","0"),("LOAD","3"),("LOAD","4")]
        require(len(ctor) == 10 and ctor[:8] == start and ctor[-1] == ("RETURN",)
                and ctor[8][:2] == ("INVOKEVIRTUAL",base) and ctor[8][3] == f"({inv}{obj})V")
        require((owner,*ctor[8][2:]) not in self.methods)
        setup = self.methods.get(tuple(ctor[8][1:]), [])
        require(len(setup) >= 17 and setup[:3] == [("INSTANCE",),("LOAD","0"),("LOAD","1")]
                and setup[3] == ("GETFIELD",INVENTORY,"player",f"L{PLAYER};")
                and setup[4][:2] == ("PUTFIELD",base) and setup[4][3] == f"L{PLAYER};"
                and setup[5:7] == [("LOAD","0"),("LOAD","1")] and setup[7][:2] == ("PUTFIELD",base)
                and setup[7][3] == inv and setup[8:11] == [("LOAD","0"),("LOAD","2"),("PUTFIELD",base,*content)]
                and setup[11:14] == [("LOAD","0"),("LOAD","0"),("GETFIELD",base,*content)]
                and setup[14][:2] == ("INVOKEVIRTUAL",base) and setup[14][3] == f"({obj})V"
                and setup[15:17] == [("LOAD","0"),("INVOKEVIRTUAL",base,entry,"()V")])
        # Do not ignore an override which might replace either bank before the
        # geometry is bound. A javac-generated checked bridge to a no-op is safe.
        hook = setup[14][2]
        require(self.methods.get((owner,hook,f"({obj})V")) == [
            ("INSTANCE",),("LOAD","0"),("LOAD","1"),("CHECKCAST",tile.kind),
            ("INVOKEVIRTUAL",owner,hook,f"(L{tile.kind};)V"),("RETURN",)]
                and self.methods.get((owner,hook,f"(L{tile.kind};)V")) == [("INSTANCE",),("RETURN",)])
        self.menu.fields[tuple(setup[7][1:])] = self.player

    def read(self, key, rule):
        owner, name, desc = key
        if name == "<init>":
            types = re.findall(r"L[^;]+;|I", desc[1:desc.index(")")])
            require(desc == "(" + "".join(types) + ")V" and types.count(f"L{INVENTORY};") == 1)
            device_args = {i for i,t in enumerate(types, 1) if t == f"L{CONTAINER};"}
            if self.paging:
                require(len(types) == 4 and types[3] == f"L{self.banks[4].kind};")
                device_args.add(4)
            require(device_args == self.banks.keys())
            args = [self.player if t == f"L{INVENTORY};" else self.banks.get(i, Value(t[1:-1]))
                    for i, t in enumerate(types, 1)]
        else:
            # A no-argument MenuBase setup method reads the actual handler from
            # its typed contentHolder and the player bank from the parent menu.
            ops = self.methods[key]
            require(desc == "()V" and set(self.banks) == {0} and len(ops) >= 6
                    and ops[:2] == [("INSTANCE",), ("LOAD","0")]
                    and ops[2][:2] == ("GETFIELD",owner) and ops[2][3] == "Ljava/lang/Object;"
                    and ops[3][0] == "CHECKCAST" and ops[4][:2] == ("GETFIELD",ops[3][1])
                    and ops[4][3].startswith("L") and ops[5][0] == "STORE")
            tile = Value(ops[3][1])
            self.menu.fields[tuple(ops[2][1:])] = tile
            tile.fields[tuple(ops[4][1:])] = self.banks[0]
            self.inherited_banks(owner, name, tile, ops[2][2:])
            args = []
        self.method(key, [self.menu, *args])
        native = []
        for local, offset, count in rule["banks"]:
            rows = [(i,x,y) for bank,i,x,y in self.entries if bank is self.banks[local]]
            start = self.paging[1]*count if self.paging else 0
            require([i for i, _, _ in rows] == list(range(start,start+count)))
            if offset is not None:
                native.extend((offset+i-start,x,y) for i,x,y in rows if x >= 0)
        player = [(i,x,y) for bank,i,x,y in self.entries if bank is self.player]
        require(len(player) == 36 and native)
        _, left, top = player[0]
        hot = player[-9][2]
        require(player == [(9+i,left+(i%9)*18,top+(i//9)*18) for i in range(27)] +
                          [(i,left+i*18,hot) for i in range(9)])
        all_xy = [(x,y) for _,x,y in native + player]
        for i,(x,y) in enumerate(all_xy):
            require(not any(abs(x-a)<16 and abs(y-b)<16 for a,b in all_xy[:i]))
        return {"slots": [list(cell) for cell in sorted(native)], "inventory": [left,top,hot]}


# Fabric 1.20.1 intermediary names for the same vanilla slot API. These
# canonicalize only class tokens (including descriptors), never mod symbols.
INTERMEDIARY = dict(zip(("1703","3917","1661","1263","1657","1735","3913"),
                        (MENU,MENU_TYPE,INVENTORY,CONTAINER,PLAYER,SLOT,CDATA), strict=True))


def intermediary(methods):
    def symbol(word):
        prefix = "net/minecraft/class_"
        if word.startswith(prefix):
            return INTERMEDIARY.get(word[len(prefix):], word)
        if word.startswith(("(", "L", "[")):
            return re.sub(r"(?<=L)net/minecraft/class_(\d+)(?=;)",
                          lambda m: INTERMEDIARY.get(m[1], m[0]), word)
        return word
    return {tuple(map(symbol,k)): [tuple(map(symbol,op)) for op in body] for k,body in methods.items()}


def release_pages(methods, rule):
    # Native pages hold at most 6*9 slots, over at most 30 independently
    # persisted pages. Exercise each legal index instead of assuming a stride.
    methods = intermediary(methods)
    key = tuple(rule["entry"])
    require(key in methods)
    field, ship = rule["page_data"]
    layout, origins = [], []
    for rows in range(1,7):
        count = rows*9
        for page in range(min(30,432//count)):
            view = PhysicalSlots(methods,key[0],key,[[4,0,count]])
            view.paging = rows,page
            bank = view.banks[4]
            bank.kind = ship
            bank.fields[ship,field,f"L{CDATA};"] = view.data
            actual = view.read(key, {"banks":[[4,0,count]]})
            if not page:
                if actual["slots"][:len(layout)] != layout:
                    raise ValueError("device page rearranges its earlier rows")
                layout = actual["slots"]
                origins.append(actual["inventory"])
            require(actual["slots"] == layout and actual["inventory"] == origins[-1])
    x,y = layout[0][1:]
    dx,dy = layout[1][1]-x,layout[9][2]-y
    require(dx >= 16 and dy >= 16 and layout == [[i,x+i%9*dx,y+i//9*dy] for i in range(54)])
    return dict(grid=[x,y,dx,dy], inventory=origins)


def physical_rules(raw):
    require(isinstance(raw, dict) and len(raw) <= 32)
    for name, rule in raw.items():
        require(isinstance(name, str) and re.fullmatch(r"[A-Z][A-Z0-9_]{0,63}", name))
        if isinstance(rule,dict) and "page_data" in rule:
            require(set(rule) == {"entry","page_data","classes"} and rule["classes"] == []
                    and isinstance(rule["page_data"],list) and len(rule["page_data"]) == 2
                    and isinstance(rule["page_data"][0],str) and re.fullmatch(r"[\w$]+",rule["page_data"][0])
                    and isinstance(rule["page_data"][1],str) and re.fullmatch(r"[\w$]+(?:/[\w$]+)+",rule["page_data"][1])
                    and isinstance(rule["entry"],list) and len(rule["entry"]) == 3
                    and all(isinstance(v,str) for v in rule["entry"])
                    and re.fullmatch(r"[\w$]+(?:/[\w$]+)+",rule["entry"][0]) and rule["entry"][1] == "<init>"
                    and rule["entry"][2] == f"(L{MENU_TYPE};IL{INVENTORY};L{rule['page_data'][1]};)V")
            continue
        require(isinstance(rule, dict) and set(rule) == {"entry", "banks", "classes"})
        entry, banks, classes = rule["entry"], rule["banks"], rule["classes"]
        require(isinstance(entry, list) and len(entry) == 3 and all(isinstance(v,str) for v in entry)
                and re.fullmatch(r"(?:<init>|[\w$]+)", entry[1]) and re.fullmatch(r"\([^()]*\)V", entry[2])
                and isinstance(classes, list) and len(classes) <= 32
                and all(isinstance(c, str) and re.fullmatch(r"[\w$]+(?:/[\w$]+)+", c) for c in [entry[0], *classes])
                and len(set(classes)) == len(classes) and isinstance(banks, list) and 0 < len(banks) <= 9)
        locals_, used = set(), set()
        for row in banks:
            require(isinstance(row,list) and len(row)==3)
            local, offset, count = row
            require(type(local) is int and 0 <= local < 16 and local not in locals_
                    and type(count) is int and 1 <= count <= 54)
            locals_.add(local)
            if offset is not None:
                require(type(offset) is int and 0 <= offset <= 54-count)
                slots = set(range(offset,offset+count))
                require(not (slots & used))
                used |= slots
        require(used)
    return raw


def physical_layout(methods, rule):
    if "page_data" in rule:
        return release_pages(methods, rule)
    key = tuple(rule["entry"])
    require(key in methods)
    return PhysicalSlots(methods, key[0], key, rule["banks"]).read(key, rule)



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
