"""Prove complete released block state defaults and finite domains from classfile evidence."""

import re

from port_classfile import (
    control_edges as _saved_control,
    control_predecessors,
    control_reachable as _saved_reachable,
    dense_array_rows,
    linear_predecessors,
    method_parameters,
    owner_method_items,
    owned_control_scope as _saved_scope,
)


BASE = "net/minecraft/world/level/block/"
STATE = BASE + "state/BlockState"


BLOCK_DEFAULTS = "src/release_block_defaults.rs"
_DEFAULT_STATE_DEFINITION = BASE + "state/StateDefinition"
_DEFAULT_BUILDER = _DEFAULT_STATE_DEFINITION + "$Builder"
_DEFAULT_HOLDER = BASE + "state/StateHolder"
_DEFAULT_PROPERTIES = BASE + "state/properties/"
_DEFAULT_PROPERTY = _DEFAULT_PROPERTIES + "Property"
_DEFAULT_BOOL = "L" + _DEFAULT_PROPERTIES + "BooleanProperty;"
_DEFAULT_DIRECTION = "L" + _DEFAULT_PROPERTIES + "DirectionProperty;"
_DEFAULT_INT = "L" + _DEFAULT_PROPERTIES + "IntegerProperty;"
_DEFAULT_ENUM = "L" + _DEFAULT_PROPERTIES + "EnumProperty;"
_DEFAULT_CATNIP_LANG = "net/createmod/catnip/lang/Lang"
_DEFAULT_LOCALE = ("GETSTATIC", "java/util/Locale", "ROOT", "Ljava/util/Locale;")
_DEFAULT_LOWER = ("INVOKEVIRTUAL", "java/lang/String", "toLowerCase", "(Ljava/util/Locale;)Ljava/lang/String;")
_DEFAULT_VANILLA = _DEFAULT_PROPERTIES + "BlockStateProperties"
_DEFAULT_DIR = "net/minecraft/core/Direction"
_DEFAULT_DEFINE = {"createBlockStateDefinition", "m_7926_"}
_DEFAULT_REGISTER = {"registerDefaultState", "m_49959_"}
_DEFAULT_STATE = {"defaultBlockState", "m_49966_"}
_DEFAULT_SET = {"setValue", "m_61124_"}
_DEFAULT_DEFINE_DESC = f"(L{_DEFAULT_BUILDER};)V"
# Reviewed vanilla literal fields, not guesses from an arbitrary Java field name.
_DEFAULT_NATIVE_FIELDS = {
    (_DEFAULT_VANILLA, name, _DEFAULT_BOOL): (prop, "bool", ("vanilla", prop))
    for name, prop in (("POWERED", "powered"), ("f_61448_", "powered"),
                       ("WATERLOGGED", "waterlogged"), ("f_61362_", "waterlogged"))
}
_DEFAULT_NATIVE_FIELDS.update({
    (owner, "FACING", _DEFAULT_DIRECTION): ("facing", "direction", ("vanilla", "facing"))
    for owner in (_DEFAULT_VANILLA, BASE + "DirectionalBlock")
})
# The native POWER property is the reviewed vanilla redstone domain, not
# a claim that the add-on locally creates an IntegerProperty.
_DEFAULT_NATIVE_FIELDS[(_DEFAULT_VANILLA, "POWER", _DEFAULT_INT)] = (
    "power", ("integer", 0, 15), ("vanilla", "power"))
_DEFAULT_KNOWN_EXTERNAL = {BASE + name for name in ("Block", "DirectionalBlock", "BaseEntityBlock",
                                                     "SimpleWaterloggedBlock", "EntityBlock")} | {
    _DEFAULT_VANILLA, "java/lang/Object"
}
# DirectionalBlock in the reviewed 1.21.1 profile declares FACING but no
# createBlockStateDefinition override; Block's default implementation is empty.
_DEFAULT_EMPTY_BUILDERS = {BASE + "Block", BASE + "DirectionalBlock"}


def _default_cfg(code, mode):
    if code[:1] != [(mode,)] or not 1 < len(code) <= 4096 or any("?" in op for op in code):
        raise ValueError("missing or opaque block-default method")
    body = code[1:]
    if any(op[:2] in {("STORE", "0"), ("INC", "0")} for op in body):
        raise ValueError("block-default receiver reassigned")
    edges = _saved_control(body)
    reachable = _saved_reachable(edges, 0)
    if any(target <= pc for pc in reachable for target in edges[pc]):
        raise ValueError("loop in block-default method")
    return body, edges, control_predecessors(edges)


def _default_unconditional(body, edges, predecessors, start, stop):
    return (_saved_scope(body, edges, start, "", None)
            and any(body[i] == ("RETURN",) for i in _saved_reachable(edges, stop))
            and linear_predecessors(predecessors, start, stop + 1))


class ReleasedBlockDefaults:
    """Prove constructor state registration and complete declared properties together."""

    def __init__(self, index, mode="--tables"):
        self.index = index
        self.methods = index.tables[mode]
        self.properties = {}
        self.catnip_verified = False

    def type_row(self, owner):
        self.index.require({owner})
        rows = list(owner_method_items(self.methods, owner, "<type>"))
        if len(rows) != 1:
            raise ValueError("missing exact block/property owner " + owner)
        key, metadata = rows[0]
        return key[2], [op[1] for op in metadata if len(op) == 2 and op[0] == "IMPLEMENTS"]

    def property(self, field, trail=()):
        owner, name, desc = field
        if field in self.properties:
            return self.properties[field]
        if owner in _DEFAULT_KNOWN_EXTERNAL:
            if ("class", owner + ".class") in self.index.hashes or owner in self.index.versioned:
                raise ValueError("release shadows reviewed vanilla property owner")
            return _DEFAULT_NATIVE_FIELDS.get(field)
        if owner in trail or len(trail) >= 12:
            raise ValueError("cyclic or deep block property inheritance")
        parent, interfaces = self.type_row(owner)
        declarations = self.methods.get((owner, "<fields>", "-"), [])
        mutable = self.methods.get((owner, "<mutable-properties>", "-"), [])
        named = [op for op in declarations + mutable if len(op) == 3 and op[1] == name]
        if named:
            if named != [("STATIC", name, desc)]:
                raise ValueError("property is not a unique static final field")
            body, edges, predecessors = _default_cfg(self.methods.get((owner, "<clinit>", "()V"), []), "STATIC")
            site = ("PUTSTATIC", *field)
            if body.count(site) != 1:
                raise ValueError("property initializer is absent or repeated")
            end = body.index(site)
            value = None
            if end and len(body[end - 1]) == 4 and body[end - 1][0] == "GETSTATIC":
                start = end - 1
                alias = body[start][1:]
                if alias[2] != desc:
                    raise ValueError("block property alias changes type")
                value = self.property(alias, (*trail, owner))
            elif (desc == _DEFAULT_BOOL and end >= 2 and len(body[end - 2]) == 2
                  and body[end - 2][0] == "STRING" and re.fullmatch(r"[a-z][a-z0-9_]*", body[end - 2][1])
                  and len(body[end - 1]) == 4 and body[end - 1][:2] == ("INVOKESTATIC", _DEFAULT_PROPERTIES + "BooleanProperty")
                  and body[end - 1][2] in {"create", "m_61465_"}
                  and body[end - 1][3] == "(Ljava/lang/String;)" + _DEFAULT_BOOL):
                start = end - 2
                value = body[start][1], "bool", field
            elif desc == _DEFAULT_INT and end >= 4:
                literal, low, high, call = body[end - 4:end]
                if (len(literal) == 2 and literal[0] == "STRING" and re.fullmatch(r"[a-z][a-z0-9_]*", literal[1])
                        and len(low) == len(high) == 2 and low[0] == high[0] == "INT"
                        and low[1].isdigit() and high[1].isdigit() and 0 <= int(low[1]) < int(high[1]) <= 255
                        and len(call) == 4 and call[:2] == ("INVOKESTATIC", _DEFAULT_PROPERTIES + "IntegerProperty")
                        and call[2] in {"create", "m_61631_"}
                        and call[3] == "(Ljava/lang/String;II)" + _DEFAULT_INT):
                    start = end - 4
                    value = literal[1], ("integer", int(low[1]), int(high[1])), field
            if value is None or not _default_unconditional(body, edges, predecessors, start, end):
                raise ValueError("unproved static block property initializer")
        else:
            inherited = [value for interface in interfaces
                         if (value := self.property((interface, name, desc), (*trail, owner))) is not None]
            if len(set(inherited)) > 1:
                raise ValueError("ambiguous interface block property")
            value = (inherited[0] if inherited else
                     self.property((parent, name, desc), (*trail, owner)))
        self.properties[field] = value
        return value

    def field(self, op):
        if len(op) != 4 or op[0] != "GETSTATIC" or op[3] not in {_DEFAULT_BOOL, _DEFAULT_DIRECTION, _DEFAULT_INT}:
            raise ValueError("unsupported default state property field")
        value = self.property(op[1:])
        if value is None:
            raise ValueError("unresolved default state property " + op[2])
        return value

    def declarations(self, owner, trail=(), *, raw=False, follow_parents=True):
        if owner in _DEFAULT_EMPTY_BUILDERS:
            return []
        if owner in trail or len(trail) >= 12:
            raise ValueError("cyclic or deep default state builder inheritance")
        parent, _ = self.type_row(owner)
        methods = [body for name in _DEFAULT_DEFINE
                   if (body := self.methods.get((owner, name, _DEFAULT_DEFINE_DESC))) is not None]
        if not methods:
            if not follow_parents:
                raise ValueError("missing direct state definition builder")
            return self.declarations(parent, (*trail, owner), raw=raw)
        if len(methods) != 1 or methods[0][:1] != [("INSTANCE",)] or len(methods[0]) > 160:
            raise ValueError("ambiguous or opaque state definition builder")
        body = methods[0][1:]
        pos, fields, inherited = 0, [], False
        while pos < len(body):
            if body[pos:] == [("RETURN",)]:
                return fields
            super_call = body[pos:pos + 1] == [("LOAD", "0")]
            if super_call:
                pos += 1
            if body[pos:pos + 1] != [("LOAD", "1")]:
                break
            pos += 1
            if pos + 1 < len(body) and body[pos][:1] == ("INT",):
                if (len(body[pos]) != 2 or not body[pos][1].isdigit()
                        or not 1 <= int(body[pos][1]) <= 16 or body[pos + 1] != ("ARRAY", _DEFAULT_PROPERTY)):
                    break
                parsed = dense_array_rows(body, pos + 2, int(body[pos][1]), 1, (("AASTORE",),))
                if parsed is None:
                    break
                rows, pos = parsed
                fields.extend(row[0] if raw else self.field(row[0]) for row in rows)
                if (pos >= len(body) or len(body[pos]) != 4 or body[pos][:2] != ("INVOKEVIRTUAL", _DEFAULT_BUILDER)
                        or body[pos][2] not in {"add", "m_61104_"}
                        or body[pos][3] != f"([L{_DEFAULT_PROPERTY};)L{_DEFAULT_BUILDER};"):
                    break
                pos += 1
                if not super_call:
                    if body[pos:pos+1] != [("POP",)]:
                        break
                    pos += 1
                    continue
            elif not super_call:
                break
            if (not super_call or inherited or pos >= len(body) or len(body[pos]) != 4
                    or body[pos][:2] != ("INVOKESPECIAL", parent)
                    or body[pos][2] not in _DEFAULT_DEFINE or body[pos][3] != _DEFAULT_DEFINE_DESC):
                break
            if follow_parents:
                fields.extend(self.declarations(parent, (*trail, owner), raw=raw))
            inherited = True
            pos += 1
        raise ValueError("unproved literal state definition builder")

    def constructor(self, owner, parent, descriptor):
        actual_parent, _ = self.type_row(owner)
        constructors = list(owner_method_items(self.methods, owner, "<init>"))
        if actual_parent != parent or len(constructors) != 1 or constructors[0][0][2] != descriptor:
            raise ValueError("review released block constructor or overloads")
        body, edges, predecessors = _default_cfg(constructors[0][1], "INSTANCE")
        # Only this instance may receive the proven final vanilla state. Let a
        # symbolic inherited member refer to the actual selected class or its
        # reviewed parent; do not accept a method declared by another class.
        receivers = {owner, parent, BASE + "Block"}
        ancestry, ancestor = {owner, parent}, parent
        for _ in range(12):
            if ("class", ancestor + ".class") not in self.index.hashes:
                break
            ancestor, _ = self.type_row(ancestor)
            if ancestor in ancestry:
                raise ValueError("cyclic block constructor ancestry")
            ancestry.add(ancestor)
            receivers.add(ancestor)
        else:
            raise ValueError("deep block constructor ancestry")
        sites = [i for i, op in enumerate(body) if len(op) == 4 and op[2] in _DEFAULT_REGISTER
                 and op[3] == f"(L{STATE};)V"]
        supers = [i for i, op in enumerate(body) if len(op) == 4 and op[:3] == ("INVOKESPECIAL", parent, "<init>")]
        if len(sites) != 1 or len(supers) != 1:
            raise ValueError("missing or repeated default registration or superclass constructor")
        end, super_at = sites[0], supers[0]
        if (super_at >= end or body[end][0] != "INVOKEVIRTUAL" or body[end][1] not in receivers
                or not _saved_scope(body, edges, super_at, owner, None)):
            raise ValueError("default registration does not follow this superclass constructor")
        tail = body[end + 1:]
        if tail != [("RETURN",)]:
            # Reviewed Zeta IZetaBlock.setCreativeTab is a presentation-only
            # default method. Permit its exact optional module-guarded tail,
            # not arbitrary helpers that could overwrite the default state.
            params = method_parameters(descriptor)
            if (parent != "org/violetmoon/zeta/block/ZetaBlock" or not params
                    or params[0] != "Lorg/violetmoon/zeta/module/ZetaModule;" or len(tail) != 10
                    or tail[:4] != [("LOAD", "1"), ("IFNONNULL", str(end + 4)), ("RETURN",), ("LOAD", "0")]
                    or len(tail[4]) != 4 or tail[4][:2] != ("GETSTATIC", "net/minecraft/world/item/CreativeModeTabs")
                    or tail[4][3] != "Lnet/minecraft/resources/ResourceKey;"
                    or len(tail[5]) != 4 or tail[5][:2] != ("GETSTATIC", BASE + "Blocks")
                    or tail[5][3] != f"L{BASE}Block;" or tail[6] not in {("INT", "0"), ("INT", "1")}
                    or len(tail[7]) != 4 or tail[7][0] != "INVOKEVIRTUAL" or tail[7][1] not in receivers
                    or tail[7][2:] != ("setCreativeTab", "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/world/level/ItemLike;Z)L" + BASE + "Block;")
                    or tail[8:] != [("POP",), ("RETURN",)]):
                raise ValueError("unproved tail after default state registration")
        def root_at(pos):
            if body[pos:pos + 2] != [("LOAD", "0"), ("LOAD", "0")]:
                return None
            start = pos + 2
            if start >= end:
                return None
            op = body[start]
            if (len(op) == 4 and op[0] == "INVOKEVIRTUAL" and op[1] in receivers
                    and op[2] in _DEFAULT_STATE and op[3] == f"()L{STATE};"):
                return start + 1
            if (len(op) == 4 and op[0] == "GETFIELD" and op[1] in receivers and op[2] == "stateDefinition"
                    and op[3] == f"L{_DEFAULT_STATE_DEFINITION};" and start + 2 < end
                    and len(body[start + 1]) == 4 and body[start + 1][:2] == ("INVOKEVIRTUAL", _DEFAULT_STATE_DEFINITION)
                    and body[start + 1][2] in {"any", "m_61090_"} and body[start + 1][3] == f"()L{_DEFAULT_HOLDER};"
                    and body[start + 2] == ("CHECKCAST", STATE)):
                return start + 3
            return None
        candidates = [(start, pos) for start in range(super_at + 1, end)
                      if (pos := root_at(start)) is not None]
        if len(candidates) != 1:
            raise ValueError("missing or ambiguous this-state default producer")
        start, pos = candidates[0]
        chosen = self.literal_assignments(body, pos, end)
        if not chosen or not _default_unconditional(body, edges, predecessors, start, end):
            raise ValueError("conditional or unreachable default registration")
        return self.complete_values(owner, chosen)

    def literal_assignments(self, body, pos, end):
        """Decode only a complete chain of literal writes to the current state."""
        chosen = {}
        while pos < end:
            name, kind, identity = self.field(body[pos])
            if name in chosen:
                raise ValueError("repeated default state property " + name)
            pos += 1
            if (kind == "bool" and body[pos:pos+1] in [[("INT", "0")], [("INT", "1")]]
                    and body[pos+1:pos+2] == [("INVOKESTATIC", "java/lang/Boolean", "valueOf", "(Z)Ljava/lang/Boolean;")]):
                value = "true" if body[pos][1] == "1" else "false"
                pos += 2
            elif (kind == "direction" and pos < end and len(body[pos]) == 4
                  and body[pos][:2] == ("GETSTATIC", _DEFAULT_DIR)
                  and body[pos][2] in {"DOWN", "UP", "NORTH", "SOUTH", "WEST", "EAST"}
                  and body[pos][3] == f"L{_DEFAULT_DIR};"):
                value = body[pos][2].lower()
                pos += 1
            elif (isinstance(kind, tuple) and kind[0] == "integer" and pos < end
                  and len(body[pos]) == 2 and body[pos][0] == "INT" and body[pos][1].isdigit()
                  and kind[1] <= int(body[pos][1]) <= kind[2]
                  and body[pos + 1:pos + 2] == [("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;")]):
                value = body[pos][1]
                pos += 2
            else:
                raise ValueError("nonliteral or mismatched default state value")
            if (pos + 1 >= end or len(body[pos]) != 4 or body[pos][0] != "INVOKEVIRTUAL"
                    or body[pos][1] not in {STATE, _DEFAULT_HOLDER} or body[pos][2] not in _DEFAULT_SET
                    or body[pos][3] != f"(L{_DEFAULT_PROPERTY};Ljava/lang/Comparable;)Ljava/lang/Object;"
                    or body[pos + 1] != ("CHECKCAST", STATE)):
                raise ValueError("unproved fluent default state assignment")
            chosen[name] = identity, value
            pos += 2
        return chosen

    def complete_values(self, owner, chosen):
        declared = self.declarations(owner)
        if (len(declared) != len(chosen) or len(set(declared)) != len(declared)
                or {(name, identity) for name, _, identity in declared} != {(name, identity) for name, (identity, _) in chosen.items()}):
            raise ValueError("default assignment does not cover the complete declared state")
        return {name: value for name, (_, value) in sorted(chosen.items())}

    def virtual_constructor(self, owner, parent, descriptor, key):
        """A selected concrete supplier uses one parent-registered virtual default."""
        props = f"L{BASE}state/BlockBehaviour$Properties;"
        parent_desc = f"({props})V"
        block = BASE + "Block"
        getter = ("getDefaultState", f"()L{STATE};")
        definition = ("getStateDefinition", f"()L{_DEFAULT_STATE_DEFINITION};")
        if (descriptor != "()V" or self.type_row(owner)[0] != parent
                or self.type_row(parent)[0] != block
                or any(("class", name + ".class") in self.index.hashes or name in self.index.versioned
                       for name in (block, STATE, _DEFAULT_HOLDER, _DEFAULT_STATE_DEFINITION))):
            raise ValueError("unproved concrete virtual-default ancestry")
        if any(len(list(owner_method_items(self.methods, name, "<init>"))) != 1 for name in (owner, parent)):
            raise ValueError("review virtual-default constructor overloads")
        if any((name, *definition) in self.methods
               or (name, "registerDefaultState", f"(L{STATE};)V") in self.methods
               for name in (owner, parent)):
            raise ValueError("virtual default shadows native state definition or registration")
        child = self.methods.get((owner, "<init>", descriptor), [])
        # The only argument producer is a static properties factory on the
        # exact selected registry identifier; it never receives this instance.
        if (len(child) != 6 or child[:3] != [("INSTANCE",), ("LOAD", "0"), ("GETSTATIC", *key)]
                or len(child[3]) != 4 or child[3][0] != "INVOKESTATIC"
                or child[3][3] != f"({key[2]}){props}"
                or child[4:] != [("INVOKESPECIAL", parent, "<init>", parent_desc), ("RETURN",)]):
            raise ValueError("unproved concrete virtual-default constructor")
        parent_init = self.methods.get((parent, "<init>", parent_desc), [])
        if (len(parent_init) != 9 or parent_init[:7] != [
                ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"),
                ("INVOKESPECIAL", block, "<init>", parent_desc),
                ("LOAD", "0"), ("LOAD", "0"), ("INVOKEVIRTUAL", parent, *getter)]
                or parent_init[7] not in {("INVOKEVIRTUAL", name, "registerDefaultState", f"(L{STATE};)V")
                                          for name in (parent, block)}
                or parent_init[8] != ("RETURN",)):
            raise ValueError("unproved parent virtual default registration")
        base_getter = self.methods.get((parent, *getter), [])
        if (len(base_getter) != 6 or base_getter[:2] != [("INSTANCE",), ("LOAD", "0")]
                or base_getter[2] not in {("INVOKEVIRTUAL", name, *definition) for name in (parent, block)}
                or base_getter[3:] != [
                    ("INVOKEVIRTUAL", _DEFAULT_STATE_DEFINITION, "any", f"()L{_DEFAULT_HOLDER};"),
                    ("CHECKCAST", STATE), ("ARETURN",)]):
            raise ValueError("unproved parent virtual default factory")
        concrete = self.methods.get((owner, *getter), [])
        if (not 4 < len(concrete) <= 160
                or concrete[:3] != [("INSTANCE",), ("LOAD", "0"), ("INVOKESPECIAL", parent, *getter)]
                or concrete[-1] != ("ARETURN",)):
            raise ValueError("unproved concrete virtual default factory")
        chosen = self.literal_assignments(concrete, 3, len(concrete) - 1)
        if not chosen:
            raise ValueError("empty concrete virtual default factory")
        return self.complete_values(owner, chosen)

    def integer_domain(self, rule):
        owner, field = rule["owner"], rule["field"]
        # The selected direct array cell must belong to the released builder,
        # but a range-only binding need not invent the other property domains.
        fields = self.declarations(owner, raw=True, follow_parents=False)
        matches = [op for op in fields if len(op) == 4 and op[2:] == (field, _DEFAULT_INT)]
        if len(matches) != 1:
            raise ValueError("missing or ambiguous direct integer property in state builder")
        name, kind, identity = self.field(matches[0])
        if name != rule["property"] or not isinstance(kind, tuple) or kind[0] != "integer":
            raise ValueError("released integer property identity changed")
        _, minimum, maximum = kind
        origin = "vanilla_power" if identity == ("vanilla", "power") else "literal"
        if origin != rule["origin"]:
            raise ValueError("review changed integer property factory or vanilla alias")
        # The native enum/model slots are reviewed, zero-based and finite.
        # A source update may not make the native model array index unsafe.
        if minimum != 0 or maximum + 1 != rule["count"]:
            raise ValueError("review released integer property range against native model domain")
        return dict(owner=owner, property=name, origin=origin, minimum=minimum, maximum=maximum)

    def enum_field(self, owner, field):
        # The released builder must refer to this exact static field. Java
        # may declare a complete EnumProperty factory through Property<T>
        # (e.g. Create's BeltBlock); the factory below still proves its type.
        references = [op for op in self.declarations(owner, raw=True, follow_parents=False)
                      if len(op) == 4 and op[:3] == ("GETSTATIC", owner, field)]
        if len(references) != 1 or references[0][3] not in {_DEFAULT_ENUM, f"L{_DEFAULT_PROPERTY};"}:
            raise ValueError("missing direct enum property in released state builder")
        descriptor = references[0][3]
        declarations = self.methods.get((owner, "<fields>", "-"), [])
        mutable = self.methods.get((owner, "<mutable-properties>", "-"), [])
        named = [op for op in declarations + mutable if len(op) == 3 and op[1] == field]
        if named != [("STATIC", field, descriptor)]:
            raise ValueError("enum property is not a static final field")
        body, edges, predecessors = _default_cfg(self.methods.get((owner, "<clinit>", "()V"), []), "STATIC")
        site = ("PUTSTATIC", owner, field, descriptor)
        if body.count(site) != 1:
            raise ValueError("enum property initializer is absent or repeated")
        return body, edges, predecessors, body.index(site), descriptor

    def literal_direction_enum_table(self, owner, rule):
        # Some source enums store a vanilla direction beside an independent
        # literal string (e.g. LimitedBarrelBlock.VerticalFacing). Prove the
        # exact constructor operands, but never interpret the direction.
        from port_table import Table, Value

        direction = f"L{_DEFAULT_DIR};"
        if ("class", _DEFAULT_DIR + ".class") in self.index.hashes or _DEFAULT_DIR in self.index.versioned:
            raise ValueError("release shadows reviewed opaque vanilla direction")
        desc = f"(Ljava/lang/String;ILjava/lang/String;{direction}I)V"
        constructors = list(owner_method_items(self.methods, owner, "<init>"))
        if len(constructors) != 1 or constructors[0][0] != (owner, "<init>", desc):
            raise ValueError("unproved literal direction enum constructor")
        code = constructors[0][1]
        if (len(code) != 15 or code[:5] != [
                ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"),
                ("INVOKESPECIAL", "java/lang/Enum", "<init>", "(Ljava/lang/String;I)V")]
                or code[-1] != ("RETURN",)):
            raise ValueError("unproved literal direction enum constructor")
        assignments = []
        for i, field_type in enumerate(("Ljava/lang/String;", direction, "I"), 3):
            at = 5 + (i - 3) * 3
            put = code[at + 2]
            if (code[at:at + 2] != [("LOAD", "0"), ("LOAD", str(i))]
                    or len(put) != 4 or put[:2] != ("PUTFIELD", owner) or put[3] != field_type):
                raise ValueError("unproved literal direction enum field assignments")
            assignments.append(("INSTANCE", put[2], field_type))
        fields = self.methods.get((owner, "<fields>", "-"), [])
        if (len(set(assignments)) != 3
                or set(op for op in fields if op[:1] == ("INSTANCE",)) != set(assignments)):
            raise ValueError("unproved final literal direction enum fields")

        init = (owner, "<clinit>", "()V")
        body, edges, _ = _default_cfg(self.methods.get(init, []), "STATIC")
        if body[-1] != ("RETURN",) or edges != [(i + 1,) for i in range(len(body) - 1)] + [()]:
            raise ValueError("unproved linear literal direction enum initialization")
        cells = [(i, op) for i, op in enumerate(body) if op[:2] == ("GETSTATIC", _DEFAULT_DIR)]
        if len(cells) != len(rule["variants"]):
            raise ValueError("unproved literal direction enum operands")
        allowed = set()
        for ordinal, (variant, (at, op)) in enumerate(zip(rule["variants"], cells, strict=True)):
            expected = ("GETSTATIC", _DEFAULT_DIR, rule["opaque_directions"][variant], direction)
            if (op != expected or at < 5 or at + 3 >= len(body)
                    or body[at - 5:at - 1] != [
                        ("NEW", owner), ("DUP",), ("STRING", variant), ("INT", str(ordinal))]
                    or len(body[at - 1]) != 2 or body[at - 1][0] != "STRING"
                    or body[at + 1:at + 4] != [
                        ("INT", str(ordinal)), ("INVOKESPECIAL", owner, "<init>", desc),
                        ("PUTSTATIC", owner, variant, f"L{owner};")]):
                raise ValueError("unproved literal direction enum operands")
            allowed.add(op[1:])

        class LiteralDirectionTable(Table):
            def constant(self, key):
                if key in allowed:
                    return Value(_DEFAULT_DIR)
                return super().constant(key)

            def fold(self, method, code, slots):
                if method != init and any(
                        op[:2] == ("GETSTATIC", _DEFAULT_DIR)
                        or (len(op) == 4 and op[0] == "GETFIELD" and op[3] == direction)
                        for op in code):
                    raise ValueError("opaque vanilla direction cannot be interpreted")
                return super().fold(method, code, slots)

        return LiteralDirectionTable

    def enum_domain(self, rule, jar, release):
        from port_layouts import enum_entries
        from port_items import nested_methods_many
        from port_settings import catnip_member

        owner, field, enum = rule["owner"], rule["field"], rule["enum"]
        body, edges, predecessors, end, descriptor = self.enum_field(owner, field)
        if (end < 3 or body[end - 3:end - 1] != [("STRING", rule["property"]), ("CLASS", f"L{enum};")]
                or len(body[end - 1]) != 4 or body[end - 1][:2] != ("INVOKESTATIC", _DEFAULT_PROPERTIES + "EnumProperty")
                or body[end - 1][2] not in {"create", "m_61587_"}
                or body[end - 1][3] != "(Ljava/lang/String;Ljava/lang/Class;)" + _DEFAULT_ENUM
                or not _default_unconditional(body, edges, predecessors, end - 3, end)):
            raise ValueError("unproved complete enum property factory or filtered enum subset")
        for alias in rule.get("aliases", []):
            alias_body, alias_edges, alias_pred, alias_end, alias_descriptor = self.enum_field(
                alias["owner"], alias["field"])
            if (not alias_end or alias_body[alias_end - 1] != ("GETSTATIC", owner, field, descriptor)
                    or (alias_descriptor == _DEFAULT_ENUM and descriptor != _DEFAULT_ENUM)
                    or not _default_unconditional(alias_body, alias_edges, alias_pred, alias_end - 1, alias_end)):
                raise ValueError("unproved shared enum property alias")
        parent, interfaces = self.type_row(enum)
        if parent != "java/lang/Enum" or "net/minecraft/util/StringRepresentable" not in interfaces:
            raise ValueError("expected a released serializable block enum")
        enum_rule = {"owner": enum, "variants": rule["variants"]}
        if "opaque_directions" in rule:
            entries = list(enum_entries(
                self.methods, enum_rule, table_factory=self.literal_direction_enum_table(enum, rule)))
        else:
            entries = list(enum_entries(self.methods, enum_rule))
        getters = [(key, code) for key, code in owner_method_items(self.methods, enum)
                   if key[1] in {"getSerializedName", "m_7912_"} and key[2] == "()Ljava/lang/String;"]
        if len(getters) != 1:
            raise ValueError("missing or ambiguous enum serialized-name method")
        getter, code = getters[0]
        values = []
        if rule["serialization"] == "literal_field":
            if (len(code) != 4 or code[:2] != [("INSTANCE",), ("LOAD", "0")]
                    or len(code[2]) != 4 or code[2][:2] != ("GETFIELD", enum) or code[2][3] != "Ljava/lang/String;"
                    or code[-1] != ("ARETURN",) or ("INSTANCE", code[2][2], code[2][3])
                    not in self.methods.get((enum, "<fields>", "-"), [])):
                raise ValueError("unproved literal enum serialized-name getter")
            values = [table.method(getter, [value]) for _, table, value in entries]
        else:
            if (len(code) < 4 or code[:2] != [("INSTANCE",), ("LOAD", "0")] or len(code[2]) != 4
                    or code[2][0] != "INVOKEVIRTUAL" or code[2][1] not in {enum, "java/lang/Enum"}
                    or code[2][2:] != ("name", "()Ljava/lang/String;")):
                raise ValueError("unproved enum name receiver")
            if rule["serialization"] == "locale_root":
                if code[3:] != [_DEFAULT_LOCALE, _DEFAULT_LOWER, ("ARETURN",)]:
                    raise ValueError("enum serialized-name is not exact ROOT locale lower-case")
            else:
                if code[3:] != [("INVOKESTATIC", _DEFAULT_CATNIP_LANG, "asId",
                                 "(Ljava/lang/String;)Ljava/lang/String;"), ("ARETURN",)]:
                    raise ValueError("enum serialized-name does not call reviewed Catnip helper")
                if not self.catnip_verified:
                    library = catnip_member(jar, release)
                    methods = nested_methods_many(jar, library, [_DEFAULT_CATNIP_LANG], outer=release)
                    if methods.get((_DEFAULT_CATNIP_LANG, "asId", "(Ljava/lang/String;)Ljava/lang/String;")) != [
                        ("STATIC",), ("LOAD", "0"), _DEFAULT_LOCALE, _DEFAULT_LOWER, ("ARETURN",)
                    ]:
                        raise ValueError("unproved embedded Catnip enum serialization")
                    self.catnip_verified = True
            # The reviewed enum symbols are ASCII uppercase plus underscores.
            # ROOT lower-casing is exact, unlike the ambient process locale.
            values = [name.lower() for name, _, _ in entries]
        if (len(values) != len(entries) or not all(isinstance(value, str) and re.fullmatch(r"[a-z0-9_]+", value)
                                                  for value in values)
                or len(set(values)) != len(values)):
            raise ValueError("invalid or duplicate serialized enum value")
        result = dict(owner=owner, property=rule["property"], enum=enum, serialization=rule["serialization"],
                      variants=dict(zip(rule["variants"], values, strict=True)))
        if "opaque_directions" in rule:
            result["opaque_directions"] = rule["opaque_directions"]
        return result


