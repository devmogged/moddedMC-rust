"""Fold finite registry tables from class-file data. No class loading or external calls."""

import re
import struct
from dataclasses import dataclass, field


@dataclass(eq=False)
class Value:
    kind: str
    data: object = None
    fields: dict = field(default_factory=dict)
    ordinal: int | None = None


@dataclass(frozen=True)
class Function:
    kind: str
    target: tuple
    captures: tuple
    invert: bool = False


def require(test):
    if not test:
        raise ValueError("unknown registry table value")


def parameters(signature):
    args, close, result = signature[1:].partition(")")
    types = re.findall(r"\[*(?:L[^;]+;|[IZFBSC])", args)
    require(signature.startswith("(") and close and result and "".join(types) == args and len(types) <= 32)
    return len(types)


def take(stack, count):
    require(0 <= count <= len(stack))
    start = len(stack) - count
    args = stack[start:]
    del stack[start:]
    return args


def branch(op, stack):
    if op == "GOTO":
        return True
    right = stack.pop()
    if op in ("IFNONNULL", "IFNULL"):
        return (right is None) == (op == "IFNULL")
    if op in ("IF_ACMPEQ", "IF_ACMPNE"):
        left = stack.pop()
        require(all(isinstance(x, Value) or x is None for x in (left, right)))
        return (left is right) == (op == "IF_ACMPEQ")
    if op.startswith("IF_ICMP"):
        left, test = stack.pop(), op[7:]
    else:
        left, right, test = right, 0, op[2:]
    require(isinstance(left, int) and isinstance(right, int))
    return {"EQ": left == right, "NE": left != right, "GE": left >= right, "LE": left <= right,
            "LT": left < right, "GT": left > right}[test]


def text(value):
    require(isinstance(value, str) and len(value) <= 256)
    return value


def integer(op, left, right):
    require(type(left) is int and type(right) is int)
    if op == "IADD":
        result = left + right
    elif op == "ISUB":
        result = left - right
    elif op == "IMUL":
        result = left * right
    else:
        require(right != 0)
        # JVM division truncates towards zero, including for negative offsets.
        quotient = abs(left) // abs(right) * (-1 if (left < 0) != (right < 0) else 1)
        result = quotient if op == "IDIV" else left - quotient * right
    require(-(1 << 31) <= result < 1 << 31)
    return result


class Table:
    """Only known values can select a branch. Discard the table on any unknown operation."""

    def __init__(self, methods):
        self.methods = methods
        self.parents = {}
        self.finals = {}
        for (owner, name, desc), body in methods.items():
            if name == "<type>":
                require(owner not in self.parents and not owner.startswith(
                    ("java/", "jdk/", "net/minecraft/", "net/neoforged/", "com/google/", "fuzs/puzzleslib/")))
                self.parents[owner] = desc
            if name == "<fields>":
                for kind, field_name, field_type in body:
                    self.finals[owner, field_name, field_type] = kind
        self.initialized = set()
        self.statics = {}
        self.sealed = False
        self.steps = 500_000
        self.cells = 100_000
        self.depth = 0

    def reserve(self, count):
        if not 0 <= count <= 4096 or self.cells < count:
            raise ValueError("registry table size limit")
        self.cells -= count

    def initialize(self, owner):
        if owner in self.initialized or owner not in self.parents:
            return
        pending = []
        for cls in tuple(self.lineage(owner)):
            if cls in self.initialized or cls not in self.parents:
                break
            self.initialized.add(cls)
            pending.append(cls)
        for cls in reversed(pending):
            key = cls, "<clinit>", "()V"
            if key in self.methods:
                self.method(key, [])

    def method(self, key, args):
        if self.depth >= 32:
            raise ValueError("registry table call depth")
        self.depth += 1
        try:
            body = self.methods[key]
            require(body[0] in (("STATIC",), ("INSTANCE",)))
            require(len(args) == parameters(key[2]) + (body[0] == ("INSTANCE",)))
            if body[0] == ("STATIC",):
                self.initialize(key[0])
            return self.fold(key, body, dict(enumerate(args)))
        except (IndexError, KeyError, TypeError, AttributeError, OverflowError, struct.error) as error:
            raise ValueError(f"unresolved table method {key[0]}.{key[1]}") from error
        finally:
            self.depth -= 1

    def fold(self, method, body, slots):
        stack = []
        pc = 0
        while 0 <= pc < len(body) - 1:
            self.steps -= 1
            if self.steps < 0 or len(stack) > 256:
                raise ValueError("registry table instruction limit")
            op, *data = body[pc + 1]
            pc += 1
            if op == "LOAD":
                stack.append(slots[int(data[0])])
            elif op == "STORE":
                slots[int(data[0])] = stack.pop()
            elif op == "INC":
                slot, inc = map(int, data)
                require(isinstance(slots[slot], int) and -(1 << 31) <= slots[slot] + inc < 1 << 31)
                slots[slot] += inc
            elif op == "DUP":
                stack.append(stack[-1])
            elif op == "POP":
                stack.pop()
            elif op == "ACONST_NULL":
                stack.append(None)
            elif op in {"INT", "FLOAT", "STRING"}:
                value, = data
                stack.append(int(value) if op == "INT" else float(value) if op == "FLOAT" else text(value))
            elif op == "CONCAT":
                stack.append(text(data[0].replace("$", text(stack.pop()))))
            elif op in {"IADD", "ISUB", "IMUL", "IDIV", "IREM"}:
                stack.append(integer(op, *take(stack, 2)))
            elif op == "FADD":
                a, b = take(stack, 2)
                require(isinstance(a, float) and isinstance(b, float))
                stack.append(struct.unpack(">f", struct.pack(">f", a + b))[0])
            elif op == "GOTO" or op.startswith("IF"):
                if branch(op, stack):
                    pc = int(data[0])
            elif op in {"TABLESWITCH", "LOOKUPSWITCH"}:
                value = stack.pop()
                require(type(value) is int and len(data) % 2 == 1)
                # Charge the full lookup against the method budget even for a loop.
                self.steps -= len(data) // 2
                targets = dict(zip(data[1::2], data[2::2], strict=True))
                require(len(targets) == len(data) // 2)
                pc = int(targets.get(str(value), data[0]))
            elif op == "NEW":
                self.reserve(1)
                self.initialize(data[0])
                stack.append(Value(data[0]))
            elif op == "ARRAY":
                size = stack.pop()
                self.reserve(size)
                stack.append([None] * size)
            elif op == "ARRAYLENGTH":
                array = stack.pop()
                require(isinstance(array, list))
                stack.append(len(array))
            elif op in {"AALOAD", "AASTORE"}:
                array, index, *tail = take(stack, 2 if op == "AALOAD" else 3)
                require(isinstance(array, list) and 0 <= index < len(array))
                if tail:
                    require(not self.sealed)
                    array[index] = tail[0]
                else:
                    stack.append(array[index])
            elif op == "GETSTATIC":
                self.initialize(data[0])
                key = tuple(data)
                if key not in self.statics:
                    self.statics[key] = self.constant(key)
                stack.append(self.statics[key])
            elif op == "PUTSTATIC":
                self.reserve(1)
                key = tuple(data)
                require(not self.sealed and method[:2] == (key[0], "<clinit>")
                        and self.finals.get(key) == "STATIC" and key not in self.statics)
                self.statics[key] = stack.pop()
            elif op == "GETFIELD":
                stack.append(stack.pop().fields[tuple(data)])
            elif op == "PUTFIELD":
                self.reserve(1)
                receiver, value = take(stack, 2)
                key = tuple(data)
                require(not self.sealed and method[:2] == (key[0], "<init>") and receiver is slots[0]
                        and self.finals.get(key) == "INSTANCE" and key not in receiver.fields)
                receiver.fields[key] = value
            elif op == "CHECKCAST":
                value = stack[-1]
                require(value is None or (isinstance(value, list) and data[0].startswith("[L"))
                        or (isinstance(value, Value) and data[0] in self.lineage(value.kind)))
            elif op == "LAMBDA":
                name, signature, kind, *target = data
                require((name, signature.split(")")[-1]) in {
                    ("get", "Ljava/util/function/Supplier;"), ("test", "Ljava/util/function/Predicate;")})
                stack.append(Function(kind, tuple(target), tuple(take(stack, parameters(signature)))))
            elif op in {"INVOKEVIRTUAL", "INVOKEINTERFACE", "INVOKESTATIC", "INVOKESPECIAL"}:
                args = take(stack, parameters(data[2]) + (op != "INVOKESTATIC"))
                result = self.resolve(op, tuple(data), args)
                if not data[2].endswith(")V"):
                    stack.append(result)
            elif op in {"RETURN", "ARETURN", "IRETURN", "FRETURN"}:
                require(len(stack) == int(op != "RETURN"))
                return stack.pop() if stack else None
            else:
                raise ValueError(f"unsupported registry table instruction {op}")
        raise ValueError("missing registry table return")

    def lineage(self, owner):
        for _ in range(32):
            yield owner
            if owner not in self.parents:
                return
            owner = self.parents[owner]
        raise ValueError("invalid registry class hierarchy")

    def apply(self, function, *args):
        require(isinstance(function, Function) and function.kind in {"STATIC", "VIRTUAL"})
        result = self.resolve("INVOKE" + function.kind, function.target, [*function.captures, *args])
        if function.invert:
            require(result in (0, 1))
            return 1 - result
        return result

    def constant(self, key):
        if key == ("java/util/Locale", "ROOT", "Ljava/util/Locale;"):
            return Value("java/util/Locale")
        raise ValueError(f"unresolved registry field {key[0]}.{key[1]}")

    def resolve(self, mode, key, args):
        owner, name, desc = key
        require(len(args) == parameters(desc) + (mode != "INVOKESTATIC"))
        if mode != "INVOKESTATIC":
            require(args[0] is not None)
        if mode == "INVOKEVIRTUAL" and isinstance(args[0], Value) and owner in self.parents:
            chain = tuple(self.lineage(args[0].kind))
            require(owner in chain)
            for cls in chain:
                if (cls, name, desc) in self.methods:
                    return self.method((cls, name, desc), args)
            if "java/lang/Enum" in chain:
                key = ("java/lang/Enum", name, desc)
        if key in self.methods:
            return self.method(key, args)
        return self.known_call(key, args)

    def known_call(self, key, args):
        owner, name, desc = key
        if key == ("java/lang/Object", "<init>", "()V"):
            return None
        if key == ("java/lang/Enum", "<init>", "(Ljava/lang/String;I)V"):
            require(type(args[2]) is int and args[2] >= 0 and args[0].ordinal is None and not self.sealed)
            args[0].data = text(args[1])
            args[0].ordinal = args[2]
            return None
        if key == ("java/lang/Enum", "ordinal", "()I"):
            require(args[0].ordinal is not None)
            return args[0].ordinal
        if key == ("java/lang/Enum", "name", "()Ljava/lang/String;"):
            return text(args[0].data)
        if key == ("java/lang/String", "toLowerCase", "(Ljava/util/Locale;)Ljava/lang/String;"):
            require(args[1] is self.statics.get(("java/util/Locale", "ROOT", "Ljava/util/Locale;")))
            return text(args[0]).lower()
        if key == ("java/lang/String", "equals", "(Ljava/lang/Object;)Z"):
            return int(text(args[0]) == text(args[1]))
        if key == ("java/lang/String", "formatted", "([Ljava/lang/Object;)Ljava/lang/String;"):
            fmt, values = args
            pieces = text(fmt).split("%s")
            require(len(pieces) == len(values) + 1 and all("%" not in p for p in pieces))
            return text(pieces[0] + "".join(text(v) + p for v, p in zip(values, pieces[1:], strict=True)))
        if owner.startswith("[L") and (name, desc) == ("clone", "()Ljava/lang/Object;"):
            require(isinstance(args[0], list))
            self.reserve(len(args[0]))
            return args[0].copy()
        if key == ("java/util/Arrays", "copyOf", "([Ljava/lang/Object;I)[Ljava/lang/Object;"):
            array, size = args
            require(isinstance(array, list))
            self.reserve(size)
            return array[:size] + [None] * max(0, size - len(array))
        if key == ("com/google/common/collect/Maps", "newLinkedHashMap", "()Ljava/util/LinkedHashMap;"):
            return {}
        if key == ("java/util/Map", "put", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"):
            target, label, value = args
            require(not self.sealed and isinstance(target, dict))
            self.reserve(1)
            old = target.get(text(label))
            target[label] = value
            return old
        if key == ("java/util/Map", "values", "()Ljava/util/Collection;"):
            self.reserve(len(args[0]))
            return list(args[0].values())
        if key in {("java/util/Collection", "stream", "()Ljava/util/stream/Stream;"),
                   ("java/util/stream/Stream", "toList", "()Ljava/util/List;")}:
            require(isinstance(args[0], list))
            return args[0]
        predicate = "Ljava/util/function/Predicate;"
        if key == ("java/util/function/Predicate", "not", f"({predicate}){predicate}"):
            fn, = args
            return Function(fn.kind, fn.target, fn.captures, not fn.invert)
        if key == ("java/util/stream/Stream", "filter", f"({predicate})Ljava/util/stream/Stream;"):
            values, fn = args
            self.reserve(len(values))
            return [value for value in values if self.apply(fn, value)]
        if key == ("java/util/List", "iterator", "()Ljava/util/Iterator;"):
            return Value("java/util/Iterator", [args[0], 0])
        if owner == "java/util/Iterator":
            values, index = args[0].data
            if (name, desc) == ("hasNext", "()Z"):
                return int(index < len(values))
            if (name, desc) == ("next", "()Ljava/lang/Object;"):
                args[0].data[1] += 1
                return values[index]
        raise ValueError(f"unsupported registry table call {owner}.{name}")
