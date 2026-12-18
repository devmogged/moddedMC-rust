"""Bounded JDK readers for local releases, with no mod code on the class path."""

import atexit
import hashlib
import re
import struct
import subprocess
import tempfile
import zipfile
from collections import Counter
from functools import cache
from pathlib import Path


def initializers(methods):
    return (code for (_, method, _), code in methods.items() if method == "<clinit>")


def constructor(owner):
    return [("NEW", owner), ("DUP",), ("INVOKESPECIAL", owner, "<init>", "()V")]


def factory_inputs(code, end):
    """Read one contiguous constructor or static factory argument tree, not the resulting objects."""
    # Work backwards from the exact consumer. Never pick a nearby literal across
    # a branch, local load or unrelated call. Preserve deferred reads as symbols.
    pos = end

    def pop():
        nonlocal pos
        if not max(0, end - 64) < pos <= len(code):
            raise ValueError("missing or oversized factory expression")
        pos -= 1
        op = code[pos]
        if "?" in op:
            raise ValueError("unresolved factory operand")
        return op

    def expression(depth):
        if depth > 4:
            raise ValueError("nested factory limit")
        op = pop()
        if op[0] in {"INT", "FLOAT"}:
            return int(op[1]) if op[0] == "INT" else float(op[1])
        if op[0] == "GETSTATIC":
            return dict(field=op[1:])
        if op[0] == "CHECKCAST":
            getter, field = pop(), pop()
            if (field[0] == "GETSTATIC" and getter[2:] == ("get", "()Ljava/lang/Object;")
                    and getter[0] in {"INVOKEVIRTUAL", "INVOKEINTERFACE"} and field[3] == f"L{getter[1]};"):
                return dict(field=field[1:], getter=getter[1:], cast=op[1])
            raise ValueError("computed factory argument")
        direct = op[0] == "INVOKESPECIAL" and op[2] == "<init>" and op[3].endswith(")V")
        if not direct and not (op[0] == "INVOKESTATIC" and op[3].endswith(";")):
            raise ValueError("unsupported factory call")
        types = re.findall(r"L[^;()]+;|[IF]", op[3].partition(")")[0])
        if len(types) > 16 or not op[3].startswith("(" + "".join(types) + ")"):
            raise ValueError("unsupported factory signature")
        args = [expression(depth + 1) for _ in types][::-1]
        for kind, value in zip(types, args):
            if type(value) is not {"I": int, "F": float}.get(kind, dict):
                raise ValueError("factory argument type mismatch")
        if direct and (pop() != ("DUP",) or pop() != ("NEW", op[1])):
            raise ValueError("missing matching allocation")
        return dict(call=op[1:], arguments=args)

    value = expression(0)
    if not isinstance(value, dict) or "call" not in value:
        raise ValueError("not a factory")
    return pos, value


def builder_call(op, owner, names, argument=""):
    return (op[0] == "INVOKEVIRTUAL" and op[1] == owner
            and op[2] in names and op[3] == f"({argument})L{owner};")


@cache
def _compiled_reader(reader, source):
    """Compile the local reader once per process. Never put a release on either class path."""
    directory = tempfile.TemporaryDirectory()
    atexit.register(directory.cleanup)
    root = Path(directory.name)
    path = root / (reader + ".java")
    path.write_bytes(source)
    cmd = ["javac", "-J-Xmx256m", "--release", "25", "-proc:none", "-encoding", "UTF-8",
           "--class-path", str(root), "-d", str(root), str(path)]
    process = subprocess.run(cmd, capture_output=True, timeout=90)
    if process.returncode:
        raise ValueError(f"JDK 25+ {reader} failed: " + process.stderr.decode(errors="replace")[:400])
    return str(root)


def read_classes(reader, frames, *options):
    # Each class has a four-byte big-endian length. A zero length terminates the stream.
    source = Path(__file__).with_name(reader + ".java").read_bytes()
    frames.extend(bytes(4))
    try:
        cmd = ["java", "-Xmx256m", "--class-path", _compiled_reader(reader, source), reader, *options]
        process = subprocess.run(cmd, input=frames, capture_output=True, timeout=90)
    except subprocess.TimeoutExpired as error:
        raise ValueError(f"{reader} exceeded 90 seconds") from error
    finally:
        del frames[-4:]
    if process.returncode:
        raise ValueError(f"JDK 25+ {reader} failed: " + process.stderr.decode(errors="replace")[:400])
    return process.stdout.decode("ascii").splitlines()


class MethodDiff:
    """Batch changed classes across release pairs, even in a mixed pack manifest."""

    def __init__(self):
        self.frames = bytearray()
        self.pending = []

    def collect(self, previous, current, before, after, changes):
        rows = {}
        with zipfile.ZipFile(previous) as old, zipfile.ZipFile(current) as new:
            for entry in changes:
                if entry["kind"] != "class":
                    continue
                path = entry["path"]
                if entry["change"] != "changed":
                    rows[path] = {"status": entry["change"]}
                    continue
                row = rows[path] = {"status": "review"}
                try:
                    sizes = [jar.getinfo(path).file_size for jar in (old, new)]
                except KeyError as error:
                    raise ValueError(f"release changed during method comparison: {path}") from error
                if not all(0 < n <= 32 << 20 for n in sizes):
                    continue
                if len(self.frames) + sum(sizes) > 64 << 20:
                    self.finish()
                for jar, release in ((old, before), (new, after)):
                    raw = jar.read(path)
                    if hashlib.sha256(raw).hexdigest() != release.hashes["class", path]:
                        raise ValueError(f"release changed during method comparison: {path}")
                    self.frames.extend(struct.pack(">I", len(raw)))
                    self.frames.extend(raw)
                self.pending.append(row)
        return rows

    def finish(self):
        if not self.pending:
            return
        lines = read_classes("CompareMethods", self.frames)
        for row, line in zip(self.pending, lines, strict=True):
            if line == "review":
                continue
            header, same, *changes = line.split("\t")
            if header not in ("same", "metadata"):
                raise ValueError("invalid class report")
            row.update(status="changed" if changes or header == "metadata" else "normalized",
                       metadata=header == "metadata", unchanged=int(same),
                       added=[], removed=[], changed=[])
            for entry in changes:
                row[{"+": "added", "-": "removed", "~": "changed"}[entry[0]]].append(entry[1:])
        self.pending.clear()
        self.frames.clear()


def summarize(rows):
    def count(key):
        return sum(len(row.get(key, ())) for row in rows.values())

    status = Counter(row["status"] for row in rows.values())
    same = sum(row.get("unchanged", 0) for row in rows.values())
    print(f"  Classes: {status['added']} new, {status['removed']} removed, {status['changed']} changed, "
          f"{status['normalized']} match after normalization, {status['review']} unparsed")
    print(f"  Methods in compared pairs: {count('added')} new, {count('removed')} removed, "
          f"{count('changed')} changed, {same} match")
    names = Counter(method.partition("(")[0] for row in rows.values() for method in row.get("changed", ()))
    repeated = [f"{name} ({n})" for name, n in names.most_common(5) if n > 1]
    if repeated:
        print("  Repeated method names:", ", ".join(repeated))
