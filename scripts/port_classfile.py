"""Bounded JDK readers for local releases, with no mod code on the class path."""

import atexit
import hashlib
import os
import re
import shutil
import struct
import subprocess
import tempfile
import threading
import time
import zipfile
from collections import Counter, defaultdict
from contextlib import contextmanager, suppress
from contextvars import ContextVar
from dataclasses import dataclass
from functools import cache
from pathlib import Path


CLASS_OWNER = re.compile(r"[A-Za-z0-9_$]+(?:/[A-Za-z0-9_$]+)*")
VERSIONED_CLASS = re.compile(r"META-INF/versions/([1-9][0-9]{0,9})/(.+)\.class")
_NUMERIC_VERSION = re.compile(r"META-INF/versions/[0-9]+/(.+)\.class")
MANIFEST_PATH = "META-INF/MANIFEST.MF"


@dataclass(frozen=True, slots=True)
class ClassMemberIndex:
    paths: tuple[str, ...]
    logical_paths: tuple[str, ...]
    conservative_shadows: frozenset[str]
    numeric_shadows: frozenset[str]
    jvm_shadows: frozenset[str]
    manifests: tuple[str, ...]

    def estimated_bytes(self):
        # Cache accounting deliberately counts each tier's shared index
        # conservatively, including the separate shadow name strings.
        references = 16 * (len(self.paths) + len(self.logical_paths) + len(self.manifests))
        shadows = (self.conservative_shadows, self.numeric_shadows, self.jvm_shadows)
        return 512 + references + sum(sum(256 + 4 * len(path) for path in group) for group in shadows)


def index_class_members(paths, manifests):
    """Keep all three existing release-shadow strengths distinct.

    Conservative detectors refuse any version-directory shadow, numeric
    detectors only conventional numeric directories, and the JVM-aware
    receiver pass additionally consults the still-verified manifest.
    """
    raw, logical, broad, numeric, jvm = [], [], set(), set(), set()
    for path in paths:
        raw.append(path)
        parts = path.split("/", 3)
        if len(parts) == 4 and parts[:2] == ["META-INF", "versions"]:
            logical.append(parts[3])
            broad.add(parts[3].removesuffix(".class"))
            if match := _NUMERIC_VERSION.fullmatch(path):
                numeric.add(match[1])
            if (match := VERSIONED_CLASS.fullmatch(path)) and 9 <= int(match[1]) <= 2_147_483_647 and CLASS_OWNER.fullmatch(match[2]):
                jvm.add(match[2])
        else:
            logical.append(path)
    return ClassMemberIndex(tuple(raw), tuple(logical), frozenset(broad),
                            frozenset(numeric), frozenset(jvm), tuple(manifests))


def _scan_class_members(hashes):
    paths, manifests = [], []
    for kind, path in hashes:
        if kind == "class":
            paths.append(path)
        elif kind == "other" and path.upper() == MANIFEST_PATH:
            manifests.append(path)
    return index_class_members(paths, manifests)


class IndexedReleaseHashes(dict):
    """Caller-owned hash mapping plus an immutable, copy-shareable path index.

    The validated Release visitor supplies the index directly from its
    existing archive pass. Compatibility callers still own a mutable dict.
    Any mutation through the mapping API invalidates only that caller's
    index, never an earlier validated clone or a sibling normalization.
    """

    __slots__ = ("_class_members",)

    def __init__(self, values=(), *, index=None, **kwargs):
        super().__init__(values, **kwargs)
        self._class_members = index

    def class_members(self):
        if self._class_members is None:
            self._class_members = _scan_class_members(self)
        return self._class_members

    def copy(self):
        return IndexedReleaseHashes(self, index=self._class_members)

    def __setitem__(self, key, value):
        self._class_members = None
        super().__setitem__(key, value)

    def __delitem__(self, key):
        self._class_members = None
        super().__delitem__(key)

    def clear(self):
        self._class_members = None
        super().clear()

    def pop(self, key, *default):
        self._class_members = None
        return super().pop(key, *default)

    def popitem(self):
        self._class_members = None
        return super().popitem()

    def setdefault(self, key, default=None):
        self._class_members = None
        return super().setdefault(key, default)

    def update(self, *args, **kwargs):
        self._class_members = None
        super().update(*args, **kwargs)

    def __ior__(self, other):
        self._class_members = None
        return super().__ior__(other)


def class_members(hashes):
    # Real releases share the immutable index. Existing synthetic or nested
    # mappings stay exact: no identity-only global memoization.
    return hashes.class_members() if isinstance(hashes, IndexedReleaseHashes) else _scan_class_members(hashes)


def retained_class_index_bytes(hashes):
    # If optional indexing failed under memory pressure, do not build that
    # same index just to calculate the cache's retained-memory estimate.
    if isinstance(hashes, IndexedReleaseHashes) and hashes._class_members is not None:
        return hashes._class_members.estimated_bytes()
    return 0


_FIELD_DESCRIPTOR = re.compile(r"\[{0,255}(?:[BCDFIJSZ]|L[^.;\[\]()/]+(?:/[^.;\[\]()/]+)*;)")


def method_descriptor(descriptor):
    """Parse one whole JVM method descriptor; field types and local widths are distinct."""
    if not isinstance(descriptor, str) or not descriptor.startswith("(") or len(descriptor) > 65535:
        return None
    fields, pos, width = [], 1, 0
    while pos < len(descriptor) and descriptor[pos] != ")":
        match = _FIELD_DESCRIPTOR.match(descriptor, pos)
        if not match:
            return None
        field = match[0]
        fields.append(field)
        # Every array/reference is one JVM local slot, even [J and [D.
        width += 2 if field in {"J", "D"} else 1
        if width > 255:
            return None
        pos = match.end()
    if pos >= len(descriptor) or descriptor[pos] != ")":
        return None
    result = descriptor[pos + 1:]
    if result != "V" and not _FIELD_DESCRIPTOR.fullmatch(result):
        return None
    return fields, result


def method_parameters(descriptor):
    parsed = method_descriptor(descriptor)
    return parsed[0] if parsed is not None else None


def parameter_slots(fields, first):
    """Give each parameter's first local slot (instance receiver is caller-owned)."""
    slots = []
    for field in fields:
        slots.append(first)
        first += 2 if field in {"J", "D"} else 1
    return slots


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
        parsed = method_descriptor(op[3])
        if (parsed is None or len(parsed[0]) > 16
                or any(kind not in {"I", "F"} and not kind.startswith("L") for kind in parsed[0])):
            raise ValueError("unsupported factory signature")
        types, _ = parsed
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


def straight_line(code):
    """Prove an unconditional linear normalized JVM sequence, never an opaque path.

    The readers have more than one dialect: both compact SWITCH and typed
    LOOKUPSWITCH/TABLESWITCH are control flow. A normal return is allowed only
    at the end of a sequence. This does not claim the operands or side effects
    are admitted; each existing factory/constructor recognizer still checks them.
    """
    returned = False
    for op in code:
        if returned or not op or not isinstance(op[0], str):
            return False
        opcode = op[0]
        if (opcode in {"?", "CONTROL_FLOW", "ATHROW", "THROW_EXCEPTION", "RET", "RET_W"}
                or opcode.startswith(("IF", "GOTO", "JSR"))
                or opcode.endswith("SWITCH")):
            return False
        returned = opcode in {"RETURN", "ARETURN", "IRETURN", "LRETURN", "FRETURN", "DRETURN"}
    return True


def control_edges(body, *, value_returns=False, typed_switches=False):
    """Explicit normalized JVM graph; preserve the original reader's rejection contract.

    The default is the original void saved-field dialect. Existing callers that
    normalized typed return instructions may opt in without copying the body.
    The bounded typed-switch dialect can likewise be selected explicitly. Their
    individual receiver, instruction, branch and admission guards stay separate.
    """
    edges = []
    for pc, op in enumerate(body):
        kind = op[0]
        if kind.startswith(("IF", "GOTO")):
            if len(op) != 2 or not op[1].isdigit() or not 0 <= int(op[1]) < len(body):
                raise ValueError("invalid saved-field branch")
            targets = (int(op[1]), pc + 1) if kind.startswith("IF") else (int(op[1]),)
        elif kind in {"RETURN", "ATHROW"} or (
                value_returns and kind in {"ARETURN", "IRETURN", "FRETURN", "DRETURN", "LRETURN"}):
            targets = ()
        elif typed_switches and kind in {"TABLESWITCH", "LOOKUPSWITCH"}:
            if (not 4 <= len(op) <= 514 or len(op) % 2
                    or any(not value.isdigit() or not 0 <= int(value) < len(body) for value in op[1::2])
                    or any(not re.fullmatch(r"-?[0-9]+", key) for key in op[2::2])):
                raise ValueError("invalid typed switch control flow")
            keys = [int(key) for key in op[2::2]]
            if (any(not -(1 << 31) <= key < 1 << 31 for key in keys)
                    or keys != sorted(set(keys))
                    or kind == "TABLESWITCH" and any(right != left + 1 for left, right in zip(keys, keys[1:]))):
                raise ValueError("invalid typed switch keys")
            targets = tuple(int(value) for value in op[1::2])
        elif kind.endswith("SWITCH") or kind.startswith(("JSR", "RET")):
            raise ValueError("unsupported saved-field control flow")
        else:
            targets = (pc + 1,)
        if any(target >= len(body) for target in targets):
            raise ValueError("saved-field control flow falls out of method")
        edges.append(targets)
    return edges


def control_reachable(edges, start, stop=None, *, forward=False):
    """Reachable program counters, omitting a reviewed node or backward edges on request."""
    seen, todo = set(), [start]
    while todo:
        pc = todo.pop()
        if pc not in seen and pc != stop:
            seen.add(pc)
            if forward:
                todo.extend(target for target in edges[pc] if target > pc)
            else:
                todo.extend(edges[pc])
    return seen


def control_predecessors(edges):
    predecessors = defaultdict(set)
    for pc, targets in enumerate(edges):
        for target in targets:
            predecessors[target].add(pc)
    return predecessors


def linear_predecessors(predecessors, start, stop):
    """No alternate incoming edge into the selected instruction region's interior."""
    return all(predecessors[pc] == {pc - 1} for pc in range(start + 1, stop))


def owned_control_scope(body, edges, pc, owner, guard):
    """Original unconditional or same-owner boolean scope proof for selected operands."""
    if pc not in control_reachable(edges, 0):
        return False
    if guard is None:
        # Every successful completion goes through this same operation.
        return not any(body[i] == ("RETURN",) for i in control_reachable(edges, 0, pc))
    predicate = [("LOAD", "0"), ("INVOKEVIRTUAL", owner, guard, "()Z")]
    for index in range(2, len(body)):
        kind = body[index][0]
        if kind not in {"IFEQ", "IFNE"} or body[index - 2:index] != predicate:
            continue
        targets = edges[index]
        yes, no = targets if kind == "IFNE" else targets[::-1]
        negative = control_reachable(edges, no)
        without = control_reachable(edges, yes, pc)
        if (pc in control_reachable(edges, yes) and pc not in negative
                and index not in control_reachable(edges, 0, index - 1)
                and index - 1 not in control_reachable(edges, 0, index - 2)
                and pc not in control_reachable(edges, 0, index)
                and not negative & without
                and not any(body[i] == ("RETURN",) for i in without)
                and not any(n <= i for i in without for n in edges[i])):
            return True
    return False


class MethodRows(dict):
    """Caller-owned normalized methods with a lazy ordered owner-key index.

    Values remain the original mutable operation lists. Index only exact
    existing keys; never load an unrequested class or infer an inherited
    declaration. Normal mapping mutation invalidates the optional index.
    """

    __slots__ = ("_owner_keys",)

    def __init__(self, values=(), **kwargs):
        super().__init__(values, **kwargs)
        self._owner_keys = None

    def owner_index(self):
        if self._owner_keys is None:
            grouped = {}
            for key in self:
                grouped.setdefault(key[0], []).append(key)
            self._owner_keys = {owner: tuple(keys) for owner, keys in grouped.items()}
        return self._owner_keys

    def copy(self):
        return MethodRows(self)

    def __setitem__(self, key, value):
        if key not in self:
            self._owner_keys = None
        super().__setitem__(key, value)

    def __delitem__(self, key):
        self._owner_keys = None
        super().__delitem__(key)

    def clear(self):
        self._owner_keys = None
        super().clear()

    def pop(self, key, *default):
        self._owner_keys = None
        return super().pop(key, *default)

    def popitem(self):
        self._owner_keys = None
        return super().popitem()

    def setdefault(self, key, default=None):
        if key not in self:
            self._owner_keys = None
        return super().setdefault(key, default)

    def update(self, *args, **kwargs):
        self._owner_keys = None
        super().update(*args, **kwargs)

    def __ior__(self, other):
        self._owner_keys = None
        return super().__ior__(other)


def owner_method_items(methods, owner, name=None):
    """Iterate one real owner (optionally method name), keeping overloads and order."""
    if isinstance(methods, MethodRows):
        try:
            index = methods.owner_index()
        except MemoryError:
            index = None
        if index is not None:
            for key in index.get(owner, ()):
                if methods._owner_keys is not index:
                    raise RuntimeError("method table changed during owner iteration")
                if name is None or key[1] == name:
                    yield key, methods[key]
            return
    # Existing manually assembled maps and lazy registration maps keep their
    # existing observed key surface; no implicit source owner read.
    for key, body in methods.items():
        if key[0] == owner and (name is None or key[1] == name):
            yield key, body


def dense_array_rows(code, start, count, width, stores):
    """Split fresh javac DUP/index/payload/store rows without admitting computed operands.

    The calling grammar retains authority for array allocation type, finite
    count limits, payload types and trailing receiver/field/return. This
    shared lower-level proof requires exact ordered indices, bounded extent,
    and every complete caller-specified store suffix.
    """
    if (type(start) is not int or type(count) is not int or type(width) is not int
            or not 0 <= start <= len(code) or count < 0 or width < 1 or not stores):
        return None
    stride = 2 + width + len(stores)
    end = start + count * stride
    if end > len(code):
        return None
    rows = []
    for index in range(count):
        pos = start + index * stride
        row = code[pos:pos + stride]
        if (tuple(row[:2]) != (("DUP",), ("INT", str(index)))
                or tuple(row[2 + width:]) != tuple(stores)):
            return None
        rows.append(list(row[2:2 + width]))
    return rows, end


def builder_call(op, owner, names, argument=""):
    return (op[0] == "INVOKEVIRTUAL" and op[1] == owner
            and op[2] in names and op[3] == f"({argument})L{owner};")


def _reader_cache_root():
    if os.environ.get("MMC_PORT_NO_READER_CACHE") == "1":
        return None
    override = os.environ.get("MMC_PORT_READER_CACHE_DIR")
    if override:
        return Path(override)
    return Path(__file__).resolve().parent.parent / "cache" / "port-classfile-readers"


@cache
def _resolve_jdk_tool_cached(name, path_env, java_home, repo_root):
    suffix = ".exe" if os.name == "nt" else ""
    leaf = name + suffix
    candidate = Path(java_home) / "bin" / leaf if java_home else None
    if candidate and candidate.is_file():
        # A worker can have an older system javac first on PATH.
        with suppress(OSError):
            with (Path(java_home) / "release").open("rb") as stream:
                version = re.search(rb'^JAVA_VERSION="(\d+)\b', stream.read(65536), re.M)
            if version and int(version[1]) >= 25:
                return str(candidate)
    if shutil.which(name, path=path_env):
        return name
    if candidate and candidate.is_file():
        return str(candidate)
    cache_dir = repo_root / "cache"
    if cache_dir.is_dir():
        for jdk in sorted(cache_dir.glob("jdk-*"), reverse=True):
            candidate = jdk / "bin" / leaf
            if candidate.is_file():
                return str(candidate)
    return name


def _resolve_jdk_tool(name, *, repo_root=None):
    """Prefer a known Java 25+ JAVA_HOME, then PATH and local fallbacks."""
    if repo_root is None:
        repo_root = Path(__file__).resolve().parents[1]
    return _resolve_jdk_tool_cached(name, os.environ.get("PATH"), os.environ.get("JAVA_HOME") or "", Path(repo_root))


_resolve_jdk_tool.cache_clear = _resolve_jdk_tool_cached.cache_clear


def _javac_fingerprint():
    resolved = _resolve_jdk_tool("javac")
    javac = shutil.which(resolved) if resolved == "javac" else resolved
    if not javac:
        return "javac:missing"
    try:
        resolved = Path(javac).resolve()
        st = resolved.stat()
        return f"{resolved}:{st.st_size}:{st.st_mtime_ns}"
    except OSError:
        return str(javac)


def _compile_reader_into(root, reader, source):
    path = root / (reader + ".java")
    path.write_bytes(source)
    cmd = [_resolve_jdk_tool("javac"), "-J-Xmx256m", "--release", "25", "-proc:none", "-encoding", "UTF-8",
           "--class-path", str(root), "-d", str(root), str(path)]
    process = subprocess.run(cmd, capture_output=True, timeout=90)
    if process.returncode:
        raise ValueError(f"JDK 25+ {reader} failed: " + process.stderr.decode(errors="replace")[:400])


@cache
def _compiled_reader(reader, source):
    """Compile the local reader once per source/JDK fingerprint. Never put a release on either class path."""
    cache_root = _reader_cache_root()
    if cache_root is not None:
        digest = hashlib.sha256(
            f"v1\0{reader}\0{_javac_fingerprint()}\0".encode("utf-8") + source
        ).hexdigest()[:24]
        entry = cache_root / f"{reader}-{digest}"
        ready = entry / ".ready"
        primary = entry / f"{reader}.class"
        if ready.is_file() and primary.is_file():
            return str(entry)
        stage = None
        try:
            cache_root.mkdir(parents=True, exist_ok=True)
            stage = Path(tempfile.mkdtemp(prefix=f".tmp-{reader}-", dir=cache_root))
            _compile_reader_into(stage, reader, source)
            (stage / ".ready").write_text("ok\n", encoding="utf-8")
            try:
                os.replace(stage, entry)
                stage = None
                return str(entry)
            except OSError:
                if ready.is_file() and primary.is_file():
                    return str(entry)
                raise
        except ValueError:
            raise
        except OSError:
            pass
        finally:
            if stage is not None:
                shutil.rmtree(stage, ignore_errors=True)

    directory = tempfile.TemporaryDirectory()
    atexit.register(directory.cleanup)
    root = Path(directory.name)
    _compile_reader_into(root, reader, source)
    return str(root)


def _reader_command(reader, source, *options):
    # Some JDKs warn on stdout even for the os+container selector itself.
    # Keep all HotSpot warnings on stderr so framed and JSON output stay clean.
    jit = [] if os.environ.get("MMC_PORT_READER_FULL_JIT") == "1" else ["-XX:TieredStopAtLevel=1"]
    return [_resolve_jdk_tool("java"), "-Xmx256m", "-Xlog:all=off:stdout",
            "-Xlog:all=warning:stderr", *jit,
            "--class-path", _compiled_reader(reader, source), reader, *options]


# A synchronous importer batch can dynamically discover many more exact
# owners after earlier reads. Keep a single bounded helper JVM for those
# requests; standalone readers and unrelated class readers keep their old path.
_REGISTRATION_PROCESS = ContextVar("registration_process", default=None)
_READER_TIMEOUT = 90
_REGISTRATION_CHUNK = 65536
_REGISTRATION_FENCE = struct.pack(">i", -1)
_REGISTRATION_END = bytes(4)
_STREAM_READER_LIMITS = {
    "CompareMethods": (0, 0),
    "ReadRegistrations": (8, 128),
    "ReadStructureRefs": (0, 0),
    "ReadPortHooks": (512, 1024),
}


class GroupedRegistrationFrames:
    """Borrow exact existing frame buffers for one synchronous grouped read.

    Keep all release/class fences, including empty groups. The caller owns
    the buffers and does not mutate them until the synchronous request ends.
    Only the standalone subprocess path needs one contiguous input image.
    """

    __slots__ = ("groups",)

    def __init__(self, groups):
        self.groups = tuple(groups)

    def __len__(self):
        return sum(map(len, self.groups)) + 4 * max(0, len(self.groups) - 1)

    def chunks(self):
        for index, group in enumerate(self.groups):
            if index:
                yield _REGISTRATION_FENCE
            if group:
                yield group

    def contiguous(self):
        return bytearray(_REGISTRATION_FENCE).join(self.groups)


class RegistrationProcess:
    """Only checked-in parser bytecode runs here; release classes are wire data."""

    def __init__(self, source, reader="ReadRegistrations"):
        self.reader = reader
        self.source = source
        self.errors = tempfile.TemporaryFile()
        self.error_at = 0
        try:
            cmd = _reader_command(reader, source, "--request-stream")
            self.child = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                          stderr=self.errors)
        except BaseException:
            self.errors.close()
            raise

    def close(self, *, kill=False):
        if self.child is None:
            return ""
        child, self.child = self.child, None
        try:
            if kill and child.poll() is None:
                child.kill()
            if not kill:
                with suppress(OSError):
                    child.stdin.close()
            try:
                child.wait(timeout=2)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
            # Previous successful requests may have JVM startup diagnostics.
            # Seek only after exit; don't move the child's live stderr offset.
            self.errors.seek(self.error_at)
            return self.errors.read(4096).decode(errors="replace")
        finally:
            with suppress(OSError):
                child.stdin.close()
            with suppress(OSError):
                child.stdout.close()
            self.errors.close()

    def request(self, chunks, options):
        child = self.child
        header = bytearray(struct.pack(">I", len(options)))
        for option in options:
            name = option.encode("ascii")
            header.extend(struct.pack(">H", len(name)))
            header.extend(name)
        result = bytearray()
        errors = []

        def send():
            try:
                child.stdin.write(header)
                for chunk in chunks:
                    child.stdin.write(chunk)
                child.stdin.write(_REGISTRATION_END)
                child.stdin.flush()
            except Exception as error:
                errors.append(error)

        def receive():
            try:
                while True:
                    prefix = child.stdout.read(4)
                    if len(prefix) != 4:
                        raise EOFError("missing registration response boundary")
                    size, = struct.unpack(">I", prefix)
                    if size == 0:
                        return
                    if size > _REGISTRATION_CHUNK:
                        raise ValueError("invalid registration response frame")
                    portion = child.stdout.read(size)
                    if len(portion) != size:
                        raise EOFError("incomplete registration response frame")
                    result.extend(portion)
            except Exception as error:
                errors.append(error)

        # Input and output may each exceed an OS pipe buffer. The existing
        # communicate() did both directions concurrently; retain that property
        # without tying the timeout to platform-specific pipe selectors.
        workers = [threading.Thread(target=send, daemon=True),
                   threading.Thread(target=receive, daemon=True)]
        deadline = time.monotonic() + _READER_TIMEOUT
        complete = False
        try:
            for worker in workers:
                worker.start()
            for worker in workers:
                worker.join(max(0, deadline - time.monotonic()))
            if any(worker.is_alive() for worker in workers):
                self.close(kill=True)
                raise ValueError(f"{self.reader} exceeded 90 seconds")
            if errors:
                # Both pumps stopped, so let a failed parser finish writing
                # its diagnostic (including the existing oversized fallback).
                detail = self.close()
                raise ValueError(f"JDK 25+ {self.reader} failed: " + (detail or str(errors[0]))) from errors[0]
            lines = result.decode("ascii").splitlines()
            # The actual parser emits no successful-request stderr. Still
            # isolate any JVM diagnostics without changing its file position.
            self.error_at = os.fstat(self.errors.fileno()).st_size
            complete = True
            return lines
        finally:
            # An interrupted caller must never reuse a partially sent request.
            if not complete:
                self.close(kill=True)
                for worker in workers:
                    if worker.is_alive():
                        worker.join()


@contextmanager
def reuse_registration_process():
    """Share warm bounded parser JVMs only during the existing synchronous, exact batch."""
    if _REGISTRATION_PROCESS.get() is not None:
        yield
        return
    scope = {"workers": {}}
    token = _REGISTRATION_PROCESS.set(scope)
    try:
        yield
    finally:
        try:
            seen = set()
            for worker in list(scope.get("workers", {}).values()) + [scope.get("worker")]:
                if worker is not None and id(worker) not in seen:
                    seen.add(id(worker))
                    worker.close()
        finally:
            _REGISTRATION_PROCESS.reset(token)


def _registration_request(scope, source, chunks, options, reader="ReadRegistrations"):
    workers = scope.setdefault("workers", {})
    worker = workers.get(reader)
    if worker is None and reader == "ReadRegistrations":
        worker = scope.get("worker")
    if worker is not None and (worker.child is None or worker.child.poll() is not None
                               or worker.source != source or worker.reader != reader):
        worker.close()
        worker = None
    if worker is None:
        worker = RegistrationProcess(source, reader=reader)
        workers[reader] = worker
        if reader == "ReadRegistrations":
            scope["worker"] = worker
    return worker.request(chunks, options)


def read_classes(reader, frames, *options):
    # Each class has a four-byte big-endian length. A zero length terminates the stream.
    source = Path(__file__).with_name(reader + ".java").read_bytes()
    try:
        scope = _REGISTRATION_PROCESS.get()
        limits = _STREAM_READER_LIMITS.get(reader)
        if (scope is not None and limits is not None and len(options) <= limits[0]
                and all(option.isascii() and len(option) <= limits[1] for option in options)):
            chunks = frames.chunks() if isinstance(frames, GroupedRegistrationFrames) else (frames,)
            # No aggregate bytearray, and no temporary mutation of the original
            # caller's frames. The worker writes the same single zero fence.
            return _registration_request(scope, source, chunks, options, reader=reader)
        if isinstance(frames, GroupedRegistrationFrames):
            frames = frames.contiguous()
        frames.extend(_REGISTRATION_END)
        try:
            cmd = _reader_command(reader, source, *options)
            process = subprocess.run(cmd, input=frames, capture_output=True, timeout=_READER_TIMEOUT)
        finally:
            del frames[-4:]
    except subprocess.TimeoutExpired as error:
        raise ValueError(f"{reader} exceeded 90 seconds") from error
    if process.returncode:
        # Preserve the actual Java exception after JVM startup diagnostics.
        raise ValueError(f"JDK 25+ {reader} failed: " + process.stderr[:4096].decode(errors="replace"))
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
