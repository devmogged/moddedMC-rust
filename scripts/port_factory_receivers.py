"""Prove the successful result of a named supplier without treating a fluent call as identity."""

import hashlib
import re
import zipfile
from collections import OrderedDict
from contextlib import contextmanager
from contextvars import ContextVar
from pathlib import Path

from port_classfile import CLASS_OWNER, MANIFEST_PATH as MANIFEST_PATH, VERSIONED_CLASS as VERSIONED_CLASS, MethodRows, class_members, reuse_registration_process
from port_items import MULTI_CLASS_VIEWS, Registrations, method_groups, method_views

STRING = "Ljava/lang/String;"
LOCATION = "net/minecraft/resources/ResourceLocation"
MAX_DEPTH = 6
MAX_CLASSES = 32
MAX_RECEIVER_CLASS = 256 << 10
OWNER = CLASS_OWNER
ARGUMENT = re.compile(r"\((L[A-Za-z0-9_$/]+;|[IZ])\)L[A-Za-z0-9_$/]+;")


MAX_MANIFEST = 64 << 10
HEADER = re.compile(rb"[A-Za-z0-9_-]{1,70}")


def possible_multi_release(data):
    """Bounded main-section reader. Malformed or repeated headers aren't proof of inactivity."""
    headers = []
    for line in re.split(rb"\r\n|\r|\n", data):
        if not line:
            break
        if line.startswith(b" "):
            if not headers:
                return True
            headers[-1].extend(line[1:])
        else:
            headers.append(bytearray(line))
    flags = []
    for header in headers:
        name, separator, value = header.partition(b": ")
        if not separator or not HEADER.fullmatch(name):
            return True
        if name.lower() == b"multi-release":
            flags.append(value.lower())
    return len(flags) > 1 or flags == [b"true"]


def versioned_owners(archive, hashes):
    """Find potentially selected class alternatives; don't pick a JVM or a loader."""
    index = class_members(hashes)
    owners = set(index.jvm_shadows)
    if not owners:
        return owners
    manifests = index.manifests
    if not manifests:
        return set()
    if len(manifests) != 1:
        return owners
    path, = manifests
    member = archive.getinfo(path)
    if member.file_size > MAX_MANIFEST:
        return owners
    raw = archive.read(member)
    if hashlib.sha256(raw).hexdigest() != hashes["other", path]:
        raise ValueError("release changed during receiver manifest analysis")
    return owners if possible_multi_release(raw) else set()


def writes_this(code, declaring, descriptor):
    """Accept only simple setter writes on this, ending in the exact same reference."""
    kind = ARGUMENT.fullmatch(descriptor)
    if (not kind or not 3 <= len(code) <= 19 or code[0] != ("INSTANCE",)
            or code[-2:] != [("LOAD", "0"), ("ARETURN",)]):
        return
    kind = kind[1]
    ops = code[1:-2]
    writes = []
    while ops:
        if len(ops) < 3 or ops[:2] != [("LOAD", "0"), ("LOAD", "1")]:
            return
        slot = 2
        field_type = kind
        if kind == f"L{LOCATION};" and ops[slot] in {
                ("INVOKEVIRTUAL", LOCATION, "getPath", "()" + STRING),
                ("INVOKEVIRTUAL", LOCATION, "getNamespace", "()" + STRING)}:
            slot += 1
            field_type = STRING
        if len(ops) <= slot:
            return
        field = ops[slot]
        if (len(field) != 4 or field[:2] != ("PUTFIELD", declaring)
                or "?" in field or field[3] != field_type or field[1:] in writes):
            return
        writes.append(field[1:])
        ops = ops[slot + 1:]
    return writes


# A production plan revisits the same registration/owner classes in several
# module generators. Only share their exact parsed method table, never ownership
# evidence or an unverified archive's class payload.
_CLASS_TABLE_REUSE = ContextVar("class_table_reuse", default=None)
MAX_TABLE_REUSE_ESTIMATE = 64 << 20
MAX_TABLE_REUSE_ENTRIES = 512


@contextmanager
def reuse_class_tables():
    if _CLASS_TABLE_REUSE.get() is not None:
        yield
        return
    token = _CLASS_TABLE_REUSE.set(dict(reader=None, tables=OrderedDict()))
    try:
        with reuse_registration_process():
            yield
    finally:
        _CLASS_TABLE_REUSE.reset(token)


def _class_table_cache():
    scope = _CLASS_TABLE_REUSE.get()
    if scope is None:
        return None
    # A checked-in reader edit mid-batch is not permission to reuse results of
    # a different parser. The actual JDK helper still compiles its own source.
    digest = hashlib.sha256(Path(__file__).with_name("ReadRegistrations.java").read_bytes()).hexdigest()
    if scope["reader"] is None:
        scope["reader"] = digest
    elif scope["reader"] != digest:
        raise ValueError("class reader changed during generation batch")
    return scope["tables"]


def _copy_methods(methods):
    # Keys and operation tuples/strings are immutable; lists and mapping are
    # intentionally caller-owned, just as when parsed afresh.
    return MethodRows((key, list(body)) for key, body in methods.items())


def _recall_class_table(cache, key):
    if cache is None or key not in cache:
        return None
    cache.move_to_end(key)
    try:
        return _copy_methods(cache[key][1])
    except MemoryError:
        cache.pop(key)
        return None


def _remember_class_table(cache, key, methods):
    if cache is None:
        return
    weight = sum(192 + sum(2 * len(part) for part in name)
                 + sum(96 + sum(2 * len(part) for part in op) for op in body)
                 for name, body in methods.items())
    if weight > MAX_TABLE_REUSE_ESTIMATE:
        return
    while cache and (len(cache) >= MAX_TABLE_REUSE_ENTRIES
                     or sum(row[0] for row in cache.values()) + weight > MAX_TABLE_REUSE_ESTIMATE):
        cache.popitem(last=False)
    try:
        cache[key] = weight, _copy_methods(methods)
    except MemoryError:
        cache.clear()


class ClassIndex:
    """Hash-checked exact class members; never load a release class in the JVM."""

    def __init__(self, archive, hashes, readers, *, max_classes=MAX_CLASSES, max_member=MAX_RECEIVER_CLASS):
        self.archive = archive
        self.hashes = hashes
        self.versioned = versioned_owners(archive, hashes)
        self.loaded = set()
        self.readable = set()
        self.max_classes = max_classes
        self.max_member = max_member
        self.readers = readers
        self.tables = {mode: MethodRows() for mode in readers}

    def read_class(self, owner):
        if not OWNER.fullmatch(owner) or owner in self.versioned:
            return
        entry = owner + ".class"
        digest = self.hashes.get(("class", entry))
        if not digest:
            return
        member = self.archive.getinfo(entry)
        if member.file_size > self.max_member:
            return
        body = self.archive.read(member)
        if hashlib.sha256(body).hexdigest() != digest:
            raise ValueError("release changed during receiver analysis")
        return body

    def add(self, names):
        todo = sorted(set(names) - self.loaded)
        if len(todo) + len(self.loaded) > self.max_classes:
            return
        selected = {}
        for owner in todo:
            if (body := self.read_class(owner)) is None:
                continue
            # Verify every actual member even when all of its views are
            # cached. Avoid building the registration frame until a mode
            # really needs this class to be parsed again.
            selected[owner] = self.hashes["class", owner + ".class"], body
        self.loaded.update(todo)
        if not selected:
            return
        cache = _class_table_cache()
        pending_by_mode, resolved_by_mode = {}, {}
        framed = {}
        # Group only identical still-required raw class selections; partial
        # cache hits never enlarge another mode's evidence or exempt a pin.
        batches = {}
        for mode, marker in self.readers.items():
            options = mode if isinstance(mode, tuple) else (mode,)
            pending, resolved = {}, {}
            for owner, (digest, body) in selected.items():
                # read_class already refused a versioned/absent/oversized
                # definition and verified the raw member digest in THIS release.
                key = owner, digest, options, marker
                if (methods := _recall_class_table(cache, key)) is None:
                    reader = framed.get(owner)
                    if reader is None:
                        reader = Registrations()
                        reader.markers = (b"",)
                        reader("class", owner + ".class", body)
                        framed[owner] = reader
                        selected[owner] = digest, None
                    pending[owner] = key, reader
                else:
                    resolved[owner] = methods
            pending_by_mode[mode], resolved_by_mode[mode] = pending, resolved
            if pending:
                key = (tuple(pending), None if mode in MULTI_CLASS_VIEWS else mode)
                batches.setdefault(key, []).append(mode)
        for (owners, _), modes in batches.items():
            first = pending_by_mode[modes[0]]
            readers = [reader for _, reader in first.values()]
            if len(modes) > 1:
                groups = method_views(readers, modes)
            else:
                mode, = modes
                options = mode if isinstance(mode, tuple) else (mode,)
                groups = ((methods,) for methods in method_groups(readers, *options))
            for owner, views in zip(owners, groups, strict=True):
                if cache is not None:
                    _class_table_cache()  # same checked-in parser across split reader groups
                for mode, methods in zip(modes, views, strict=True):
                    marker = self.readers[mode]
                    if ((marker is not None and not any(k[:2] == (owner, marker) for k in methods))
                            or any(k[0] != owner for k in methods)):
                        raise ValueError("class name differs from its release entry")
                    resolved_by_mode[mode][owner] = methods
                    _remember_class_table(cache, pending_by_mode[mode][owner][0], methods)
        # Keep the original per-view sorted owner and method insertion order
        # even when the grouped JDK stream is class-major or partially cached.
        for mode in self.readers:
            for owner in selected:
                self.tables[mode].update(resolved_by_mode[mode][owner])
        if cache is not None:
            _class_table_cache()
        self.readable.update(selected)

    def require(self, names):
        """Select exact required classes, with no optional discovery fallback."""
        required = set(names)
        if not required:
            raise ValueError("empty required class selection")
        self.add(required)
        for mode, marker in self.readers.items():
            # Compact/goal/switch readers can legitimately emit no rows.
            # A verified raw class member plus no rows conveys no method evidence.
            found = (self.readable if marker is None
                     else {owner for owner, kind, _ in self.tables[mode] if kind == marker})
            if missing := required - found:
                raise ValueError("missing, version-specific or oversized required class: " + min(missing))


class ReceiverIndex(ClassIndex):
    """The existing bounded receiver-dispatch view."""

    def __init__(self, archive, hashes):
        super().__init__(archive, hashes, {"--factory-receivers": "<receiver>"})
        self.methods = self.tables["--factory-receivers"]


def returned(families, jar, hashes):
    """Add return identity evidence only; a loader or Rust binding still needs review."""
    with zipfile.ZipFile(jar) as archive:
        index = ReceiverIndex(archive, hashes)
        lookups = []
        for row in families:
            site = row["allocation"]
            owner = site["type"]
            if owner in index.versioned or row["factory"][0] in index.versioned:
                row["result_review"] = "versioned allocation or factory class selection unresolved"
            elif ("class", owner + ".class") not in hashes:
                row["result_review"] = "allocation class absent from release"
            elif "then" not in site and "declared_return" not in site:
                row["result"] = dict(type=owner, flow="new")
            else:
                row["result_review"] = "receiver or declared type could not be proved"
                if "declared_return" in site or site["then"][0] == owner:
                    lookups.append((row, owner, ()))
        for _ in range(MAX_DEPTH):
            if not lookups:
                break
            index.add(owner for _, owner, _ in lookups)
            next_lookups = []
            for row, owner, seen in lookups:
                if owner in index.versioned:
                    row["result_review"] = "versioned receiver declaration or ancestor selection unresolved"
                    continue
                site = row["allocation"]
                if "declared_return" in site:
                    parent = site["declared_return"]
                    if owner == parent and (owner, "<receiver>", "-") in index.methods:
                        row["result"] = dict(type=site["type"], flow="new", assignable_to=parent,
                                             hierarchy=[(c, hashes["class", c + ".class"]) for c in (*seen, owner)])
                        del row["result_review"]
                        continue
                else:
                    name, desc = site["then"][1:]
                    key = owner, name, desc
                    if key in index.methods:
                        # An unknown, inaccessible, overridden or conditional declaration
                        # is not permission to fall through to an ancestor implementation.
                        writes = writes_this(index.methods[key], owner, desc)
                        if writes is not None:
                            row["result"] = dict(type=site["type"], flow="same_receiver", declaration=key,
                                                 source_sha256=hashes["class", owner + ".class"], writes=writes)
                            del row["result_review"]
                        continue
                info = index.methods.get((owner, "<receiver>", "-"))
                parent = info[0][1] if info else None
                if parent and parent not in seen and ("class", parent + ".class") in hashes:
                    next_lookups.append((row, parent, (*seen, owner)))
            lookups = next_lookups
