"""Recover menu samples drawn by a screen rather than added to its container."""

import re

from port_table import Table, Value, require

STACK = "net/minecraft/world/item/ItemStack"
GRAPHICS = "net/minecraft/client/gui/GuiGraphicsExtractor"
LIST = "java/util/List"
ADD = ("INVOKEINTERFACE", LIST, "add", "(Ljava/lang/Object;)Z")
ITERATE = ("INVOKEINTERFACE", LIST, "iterator", "()Ljava/util/Iterator;")
BUTTON = "net/minecraft/client/gui/components/Button"
FONT = "net/minecraft/client/gui/Font"
LISTENER = "net/minecraft/client/gui/components/events/GuiEventListener"
CALLBACKS = f"L{BUTTON}$OnPress;L{BUTTON}$CreateNarration;)V"


def region(body, start, end):
    """Rebase a self-contained loop onto the bounded table interpreter."""
    code = [("INSTANCE",)]
    for i, op in enumerate(body):
        inside = start <= i < end
        if op[0] in ("TABLESWITCH", "LOOKUPSWITCH", "JSR", "RET"):
            raise ValueError("unsupported menu control flow")
        if op[0].startswith("IF") or op[0] == "GOTO":
            target = int(op[1]) + 1
            if inside:
                require(start <= target <= end)
                op = (op[0], str(target - start))
            else:
                require(target < start or (i >= end and target >= end))
        if inside:
            require(not op[0].endswith("RETURN"))
            code.append(op)
    return code + [("RETURN",)]


class Samples(Table):
    """Items and counts remain opaque. Only the loop can produce a slot index."""

    def __init__(self, screen, menu, widget, field, code, left, top):
        self.key = screen, "samples", "()V"
        super().__init__({self.key: code})
        self.steps = 20_000
        self.screen = Value(screen)
        self.widget = widget
        self.items = Value(LIST)
        self.origin = left, top
        self.entries = []
        source = Value(menu)
        self.screen.fields[field] = self.items
        self.screen.fields[screen, "leftPos", "I"] = left
        self.screen.fields[screen, "topPos", "I"] = top
        for op, *args in code:
            if op != "GETFIELD":
                continue
            owner, _, desc = args
            if owner == screen and desc == f"L{menu};":
                self.screen.fields[tuple(args)] = source
            if owner == menu and re.fullmatch(r"L[\w$/]+;", desc):
                source.fields[tuple(args)] = Value(desc[1:-1])
        self.method(self.key, [self.screen])

    def resolve(self, mode, key, args):
        owner, name, desc = key
        if mode == "INVOKEVIRTUAL" and args[0].kind == owner:
            if name.startswith("get") and re.fullmatch(r"\(\)L[\w$/]+;", desc):
                return Value(desc[3:-1])
            if (name, desc) == ("getStackInSlot", f"(I)L{STACK};"):
                require(type(args[1]) is int)
                return Value(STACK, args[1])
            if key == (STACK, "getCount", "()I"):
                return args[0]  # Check the count belongs to the same sample.
        if (mode == "INVOKESPECIAL" and (owner, name) == (self.widget, "<init>")
                and re.fullmatch(rf"\(L[\w$/]+;L{STACK};IIIIIZ\)V", desc)):
            obj, screen, item, x, y, count, left, top, visible = args
            require(obj.kind == self.widget and screen is self.screen and item is count
                    and item.kind == STACK and type(item.data) is int and visible == 1
                    and type(x) is int and type(y) is int and (left, top) == self.origin)
            obj.data = (False, item.data, x - left, y - top)
            return
        if (mode, *key) == ADD and args[0] is self.items:
            require(args[1].kind == self.widget and args[1].data is not None and len(self.entries) < 54)
            self.entries.append(args[1].data)
            return Value("?")
        raise ValueError(f"unsupported sample grid call {owner}.{name}{desc}")


def draw_loop(body, index, screen, widget):
    """Every element of the sample list must be drawn once without a predicate."""
    loop = body[index:index+17]
    require(len(loop) == 17 and loop[1][0] == loop[8][0] == "STORE")
    cursor, sample = loop[1][1], loop[8][1]
    iterator = "java/util/Iterator"
    require(loop[2:] == [
        ("LOAD", cursor), ("INVOKEINTERFACE", iterator, "hasNext", "()Z"), ("IFEQ", str(index + 16)),
        ("LOAD", cursor), ("INVOKEINTERFACE", iterator, "next", "()Ljava/lang/Object;"),
        ("CHECKCAST", widget), ("STORE", sample), ("LOAD", sample), ("LOAD", "1"), ("LOAD", "0"),
        ("GETFIELD", screen, "font", f"L{FONT};"), ("LOAD", "2"), ("LOAD", "3"),
        ("INVOKEVIRTUAL", widget, "drawSlot", f"(L{GRAPHICS};L{FONT};II)V"), ("GOTO", str(index + 1))])


def samples(methods, rule):
    screen, menu, widget = rule["screen"], rule["menu"], rule["ghost"]
    body = methods.get((screen, "extractBackground", f"(L{GRAPHICS};IIF)V"), [])
    starts = [i for i, op in enumerate(body) if op[:2] == ("PUTFIELD", screen)
              and op[3] == f"L{LIST};" and body[i-2:i] == [("LOAD", "0"),
              ("INVOKESTATIC", "com/google/common/collect/Lists", "newArrayList", "()Ljava/util/ArrayList;")]]
    if len(starts) != 1 or body.count(ADD) != 1 or body.count(ITERATE) != 1:
        raise ValueError(f"{screen}: expected one sample list and draw loop")
    start = starts[0]
    end = body.index(ITERATE) - 2
    field = body[start][1:]
    require(start < end and body[end:end+2] == [("LOAD", "0"), ("GETFIELD", *field)])
    draw_loop(body, end + 2, screen, widget)
    code = region(body, start + 1, end)
    require(all(op[0] not in ("GETSTATIC", "PUTSTATIC", "PUTFIELD") for op in code))
    # A hard-coded screen origin would look correct at (0,0) alone.
    entries = Samples(screen, menu, widget, field, code, 0, 0).entries
    if entries != Samples(screen, menu, widget, field, code, 607, 313).entries:
        raise ValueError(f"{screen}: sample coordinates depend on screen origin")
    return entries


def buttons(methods, rule, width, height):
    """Read fixed widget anchors. The native action for each field is explicit."""
    widget, screen, bindings = rule["widget"], rule["screen"], rule["buttons"]
    constructors = [(desc, ops) for (cls, name, desc), ops in methods.items() if cls == widget and name == "<init>"]
    if len(constructors) != 1:
        raise ValueError(f"{widget}: expected one button constructor")
    (desc, ctor), = constructors
    require((widget, "<type>", BUTTON) in methods and len(ctor) > 10
            and desc == "(IILjava/lang/String;" + CALLBACKS
            and ctor[:4] == [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2")]
            and ctor[4][0] == ctor[5][0] == "INT" and ctor[6:11] == [
                ("LOAD", "3"), ("INVOKESTATIC", "net/minecraft/network/chat/Component", "translatable",
                                "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;"),
                ("LOAD", "4"), ("LOAD", "5"),
                ("INVOKESPECIAL", BUTTON, "<init>", "(IIIILnet/minecraft/network/chat/Component;" + CALLBACKS)])
    w, h = int(ctor[4][1]), int(ctor[5][1])
    body = methods.get((screen, "init", "()V"), [])
    result = {}
    if any(op[0].startswith("IF") or op[0] in ("GOTO", "TABLESWITCH", "LOOKUPSWITCH") for op in body):
        raise ValueError(f"{screen}: conditional widget layout")
    for i, op in enumerate(body):
        if op != ("NEW", widget):
            continue
        start = body[i:i+10]
        require(len(start) == 10 and start[1:4] == [
            ("DUP",), ("LOAD", "0"), ("GETFIELD", screen, "leftPos", "I")]
            and start[4][0] == start[8][0] == "INT" and start[9] == ("IADD",)
            and start[5:8] == [("IADD",), ("LOAD", "0"), ("GETFIELD", screen, "topPos", "I")])
        x, y = int(start[4][1]), int(start[8][1])
        require(body[i-2:i] == [("LOAD", "0"), ("LOAD", "0")] and i+11 < len(body)
                and body[i+10][0] in ("TEXT", "STRING"))
        captures = body[i+11] == ("LOAD", "0")
        tail = i + 13 + int(captures)
        receiver = f"L{screen};" if captures else ""
        require(tail + 3 < len(body)
                and body[tail-2][:3] == ("LAMBDA", "onPress", f"({receiver})L{BUTTON}$OnPress;")
                and body[tail-1] == ("GETSTATIC", screen, "DEFAULT_NARRATION", f"L{BUTTON}$CreateNarration;")
                and body[tail] == ("INVOKESPECIAL", widget, "<init>", desc)
                and body[tail+1] == ("INVOKEVIRTUAL", screen, "addRenderableWidget", f"(L{LISTENER};)L{LISTENER};")
                and body[tail+2] == ("CHECKCAST", widget) and body[tail+3][:2] == ("PUTFIELD", screen)
                and body[tail+3][3] == f"L{widget};" and 0 <= x < x+w <= width and 0 <= y < y+h <= height)
        field = body[tail+3][2]
        if field not in bindings or field in result:
            raise ValueError(f"{screen}: review button {field}")
        result[field] = dict(slot=bindings[field], x=x, y=y, width=w, height=h)
    if result.keys() != bindings.keys():
        raise ValueError(f"{screen}: review changed button fields")
    return list(result.values())
