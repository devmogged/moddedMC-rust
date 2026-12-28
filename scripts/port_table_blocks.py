"""Recognize finite block-family declarations behind Puzzles Lib registration loops."""

import hashlib
import math
import re
import struct
import zipfile
from collections import Counter

import port_blocks as blocks
from port_classfile import class_members
from port_items import MAX_REGISTRATION_BYTES, Registrations, method_groups
from port_jar import MAX_MEMBER, identifier
from port_table import Function, Table, Value, require, text
from port_wrappers import LOCATION, PARAMS, PUZZLES, REFERENCE, STRING, SUPPLIER

CONSTRUCTOR = "fuzs/puzzleslib/api/core/v1/ModConstructor"
BUILTINS = "net/minecraft/core/registries/BuiltInRegistries"
REGISTRY = "net/minecraft/core/DefaultedRegistry"
MATERIAL = f"L{blocks.SETTINGS};"
REGISTER = ("INVOKEINTERFACE", PUZZLES, "registerBlock", PARAMS + REFERENCE)
PAIR = ("INVOKEINTERFACE", PUZZLES, "registerBlockItem", "(Lnet/minecraft/core/Holder;)" + REFERENCE)
EMPTY_INIT = [("INSTANCE",), ("LOAD", "0"), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V")]


def index(release):
    """Only index full control flow if the cheaper first pass found a family loop."""
    reg = Registrations()
    with zipfile.ZipFile(release.source_path) as jar:
        for (kind, path), digest in release.hashes.items():
            if kind != "class" or path.startswith("META-INF/"):
                continue
            try:
                entry = jar.getinfo(path)
            except KeyError as error:
                raise ValueError("missing registry class") from error
            if entry.file_size > MAX_MEMBER or len(reg.classes) + entry.file_size + 4 > MAX_REGISTRATION_BYTES:
                raise ValueError("registry table classes exceed import limits")
            raw = jar.read(entry)
            if hashlib.sha256(raw).hexdigest() != digest:
                raise ValueError("registry class changed during analysis")
            reg.classes.extend(struct.pack(">I", len(raw)))
            reg.classes.extend(raw)
    return next(method_groups([reg], "--tables"))


def entries(methods):
    """Require the loader to construct the callback that unconditionally registers the family."""
    types = {owner: rows for (owner, method, _), rows in methods.items() if method == "<type>"}
    for loader, rows in types.items():
        for op, namespace in rows:
            if op != "MOD" or namespace == "minecraft" or not identifier(namespace):
                continue
            init = methods.get((loader, "<init>", "()V"), [])
            if (len(init) < 7 or init[:4] != [*EMPTY_INIT, ("STRING", namespace)]
                    or init[4][:4] != ("LAMBDA", "get", "()" + SUPPLIER, "CONSTRUCTOR")
                    or init[4][5:] != ("<init>", "()V")
                    or init[5] != ("INVOKESTATIC", CONSTRUCTOR, "construct", PARAMS + "V")):
                continue
            owner = init[4][4]
            if (("IMPLEMENTS", CONSTRUCTOR) not in types.get(owner, ())
                    or methods.get((owner, "<init>", "()V")) != [*EMPTY_INIT, ("RETURN",)]):
                continue
            callback = methods.get((owner, "onConstructMod", "()V"), [])
            if (len(callback) != 3 or callback[0] != ("INSTANCE",) or callback[1][0] != "INVOKESTATIC"
                    or callback[1][3] != "()V" or callback[2] != ("RETURN",)):
                continue
            key = callback[1][1:]
            body = methods.get(key, [])
            if REGISTER in body and PAIR in body:
                yield namespace, key, (loader, owner, key[0])


class BlockTable(Table):
    def __init__(self, methods, namespace):
        super().__init__(methods)
        self.namespace = namespace
        self.templates = blocks.templates()[0]
        self.registrations = {}
        self.paired = set()

    def constant(self, key):
        owner, name, desc = key
        if key == (BUILTINS, "BLOCK", f"L{REGISTRY};"):
            return Value(REGISTRY)
        if owner == blocks.BASE + "Blocks" and desc == f"L{blocks.BLOCK};" and re.fullmatch("[A-Z0-9_]+", name):
            return Value(blocks.BLOCK, name)
        return super().constant(key)

    def known_call(self, key, args):
        owner, name, desc = key
        if key == (PUZZLES, "from", f"({STRING})L{PUZZLES};"):
            require(args == [self.namespace])
            return Value(PUZZLES)
        if key == REGISTER[1:]:
            registry, path, supplier = args
            require(not self.sealed and registry.kind == PUZZLES and isinstance(supplier, Function))
            require(path not in self.registrations and len(self.registrations) < 1024)
            holder = Value(REFERENCE, (text(path), supplier))
            self.registrations[path] = holder
            return holder
        if key == PAIR[1:]:
            registry, holder = args
            require(not self.sealed and registry.kind == PUZZLES and holder.kind == REFERENCE)
            require(holder not in self.paired)
            self.paired.add(holder)
            return Value(REFERENCE)
        if key == (REGISTRY, "getKey", f"(Ljava/lang/Object;)L{LOCATION};"):
            require(args[0] is self.statics[(BUILTINS, "BLOCK", f"L{REGISTRY};")])
            require(args[1].kind == blocks.BLOCK)
            return Value(LOCATION, self.templates[args[1].data]["template"].removeprefix("minecraft:"))
        if key == (LOCATION, "getPath", "()" + STRING):
            return text(args[0].data)
        if key == (blocks.SETTINGS, "ofFullCopy", f"(L{blocks.BEHAVIOUR};){MATERIAL}"):
            require(self.sealed and args[0].kind == blocks.BLOCK)
            source = args[0].data
            return Value(blocks.SETTINGS, (source, dict(self.templates[source])))
        if key == (blocks.SETTINGS, "strength", f"(FF){MATERIAL}"):
            material, hardness, resistance = args
            require(all(isinstance(v, float) and math.isfinite(v) and v >= 0 for v in args[1:]))
            material.data[1].update(hardness=hardness, resistance=resistance)
            return material
        if key == (blocks.BLOCK, "defaultBlockState", f"()L{blocks.STATE};"):
            return Value(blocks.STATE, args[0].data)
        if owner == blocks.BLOCK and desc == "()F" and name in {"defaultDestroyTime", "getExplosionResistance"}:
            field = "hardness" if name == "defaultDestroyTime" else "resistance"
            return float(self.templates[args[0].data][field])
        if owner in blocks.SHAPES and name == "<init>":
            kind = blocks.SHAPES[owner]
            require(self.sealed and args[0].kind == owner and args[0].data is None
                    and args[-1].kind == blocks.SETTINGS)
            source, spec = args[-1].data
            if kind == "stairs":
                require(desc == f"(L{blocks.STATE};{MATERIAL})V" and args[1].data == source)
            else:
                require(desc == f"({MATERIAL})V")
            copy = dict(spec)
            if copy.get("axis") and kind != "pillar":
                # These two vanilla pillars use a fixed map color on every axis.
                require(source in {"BASALT", "DEEPSLATE"})
                del copy["axis"]
            args[0].data = copy
            return None
        return super().known_call(key, args)

    def family(self, root):
        self.method(root, [])
        require(self.registrations and self.paired == set(self.registrations.values()))
        self.sealed = True
        result = {}
        for path, holder in self.registrations.items():
            _, supplier = holder.data
            block = self.apply(supplier)
            require(isinstance(block, Value) and block.kind in blocks.SHAPES and isinstance(block.data, dict))
            result[f"{self.namespace}:{path}"] = supplier.target, blocks.SHAPES[block.kind], block.data
        return result


def families(reg, release):
    if not reg.tables:
        return {}, {}
    methods = index(release)
    declarations, skipped = {}, {}
    roots = list(entries(methods))
    if len(roots) > 8:
        return {}, {"<registry>": "registry table entry point limit"}
    counts = Counter(ns for ns, _, _ in roots)
    shadowed = class_members(release.hashes).numeric_shadows
    for namespace, root, owners in roots:
        try:
            if counts[namespace] != 1:
                raise ValueError("ambiguous registry entry point")
            # The full table reader proves base entrypoint bodies only.
            # Do not admit the family when a selected direct owner may differ.
            ambiguous = sorted(set(owners) & shadowed)
            if ambiguous:
                raise ValueError("versioned shadow of direct registry entry owner: " + ", ".join(ambiguous))
            declarations.update(BlockTable(methods, namespace).family(root))
        except ValueError as error:
            skipped[f"{namespace}:<registry>"] = str(error)
    return declarations, skipped
