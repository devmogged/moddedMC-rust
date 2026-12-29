"""Trace raw structure-loot and named predicate dependencies and receipts."""

from collections import defaultdict

from port_jar import CONDITIONS, canonical
from port_structure_metadata import entries, key
from port_structure_processors import LOOT

PREDICATE = "predicate"
MAX_LOOT_CONDITION_DEPTH = 128  # native Parser::condition recursion guard
TEMPLATE = "structure"


def resource(kind, name):
    ns, path = key(name).split(":")
    return canonical(f"{ns}/{kind}/{path}" + (".nbt" if kind == TEMPLATE else ".json"))


def nested_loot(value):
    if isinstance(value, list):
        for child in value:
            yield from nested_loot(child)
    elif isinstance(value, dict):
        # Loot entries and functions legitimately have vanilla conditions.
        if value.keys() & (CONDITIONS - {"conditions"}):
            raise ValueError("conditional loot data")
        if value.get("type") in ("minecraft:loot_table", "loot_table"):
            target = value.get("value", value.get("name"))
            if not isinstance(target, dict):
                yield LOOT, target
        for child in value.values():
            yield from nested_loot(child)


def loot_kind(value):
    # The native dynamic loot parser admits the short spelling too.
    kind = value.get("type", value.get("condition", value.get("function")))
    return kind.removeprefix("minecraft:") if isinstance(kind, str) else ""


def predicate_reference(name, depth, receipt):
    if receipt is not None:
        path = resource(PREDICATE, name)
        references = receipt["references"]
        # The named condition is parsed at depth+1, including the local
        # composite prefix. Multiple references keep their deepest entry.
        references[path] = max(references.get(path, 0), depth + 1)
    return PREDICATE, name


def predicate_dependencies(value, depth=0, *, receipt=None):
    """Trace the named condition forms the dynamic loot parser resolves."""
    if depth >= MAX_LOOT_CONDITION_DEPTH:
        raise ValueError("loot predicate nesting exceeds native condition limit")
    if receipt is not None:
        receipt["local"] = max(receipt["local"], depth)
    if isinstance(value, str):
        yield predicate_reference(value, depth, receipt)
        return
    if isinstance(value, list):
        for child in value:
            yield from predicate_dependencies(child, depth + 1, receipt=receipt)
        return
    if not isinstance(value, dict):
        raise ValueError("invalid loot condition")
    if value.keys() & (CONDITIONS - {"conditions"}):
        raise ValueError("conditional loot predicate data")
    kind = loot_kind(value)
    if kind == "reference":
        yield predicate_reference(value.get("name"), depth, receipt)
    elif kind in ("all_of", "any_of"):
        for term in entries(value.get("terms")):
            yield from predicate_dependencies(term, depth + 1, receipt=receipt)
    elif kind == "inverted":
        yield from predicate_dependencies(value.get("term"), depth + 1, receipt=receipt)
    # Other native condition types have their own leaf payloads. This is
    # dependency tracing, not full condition or registry semantic validation.


def loot_predicate_sites(table, *, receipt=None):
    """Walk actual pool, entry and function condition positions, not item data."""
    def conditions(node):
        fields = [field for field in ("condition", "conditions") if field in node]
        if len(fields) > 1:
            raise ValueError("ambiguous loot condition fields")
        if fields:
            yield from predicate_dependencies(node[fields[0]], receipt=receipt)

    def functions(node):
        fields = [field for field in ("modifier", "functions") if field in node]
        if len(fields) > 1:
            raise ValueError("ambiguous loot function fields")
        if fields:
            value = node[fields[0]]
            rows = value if isinstance(value, list) else [value]
            for function in rows:
                if isinstance(function, dict):
                    yield from conditions(function)

    def visit_entry(entry):
        if not isinstance(entry, dict):
            raise ValueError("invalid loot entry")
        yield from conditions(entry)
        yield from functions(entry)
        kind = loot_kind(entry)
        # Native Parser::entry rejects an unrecognized effective kind and
        # that failure propagates to the enclosing pool/table, not a skipped entry.
        if kind not in ("item", "dynamic", "empty", "alternatives", "group",
                        "sequence", "tag", "loot_table"):
            raise ValueError(f"review unsupported native loot entry kind {kind!r}")
        if kind in ("alternatives", "group", "sequence"):
            for child in entries(entry.get("children", [])):
                yield from visit_entry(child)
        elif kind == "loot_table":
            inline = entry.get("value", entry.get("name"))
            if isinstance(inline, dict):
                yield from visit_table(inline)
            elif isinstance(inline, str) and "type" not in entry:
                # Native kind also falls back to condition/function, while
                # the named dependency scan recognizes explicit type only.
                raise ValueError("review implicit named loot table entry discriminator")

    def visit_table(value):
        if not isinstance(value, dict):
            raise ValueError("invalid loot table")
        yield from functions(value)
        for pool in entries(value.get("pools", [])):
            if not isinstance(pool, dict):
                raise ValueError("invalid loot pool")
            yield from conditions(pool)
            yield from functions(pool)
            # Unlike the table's optional pools, the native parser requires
            # every present pool to provide its entries array (which may be empty).
            if "entries" not in pool:
                raise ValueError("missing loot pool entries")
            for entry in entries(pool["entries"]):
                yield from visit_entry(entry)

    yield from visit_table(table)


def excessive_predicate_depth(receipts):
    """Longest known condition depth, weighted across named local files.

    Each loot condition starts at zero. Named lookups enter at depth+1
    after any local composite prefix. Process the acyclic portion from
    leaves back to parents, once per resource; cycles already require
    separate review. Hashed opaque engine leaves count their entry depth,
    not unknown contents beyond that entry.
    """
    parents = defaultdict(list)
    remaining, depths = {}, {}
    for path, receipt in receipts.items():
        remaining[path] = 0
        depths[path] = receipt["local"]
        for target, offset in receipt["references"].items():
            if target in receipts:
                parents[target].append((path, offset))
                remaining[path] += 1
            else:
                depths[path] = max(depths[path], offset)
    ready = [path for path, count in remaining.items() if count == 0]
    excessive = set()
    while ready:
        resolved = ready.pop()
        if depths[resolved] >= MAX_LOOT_CONDITION_DEPTH:
            excessive.add(resolved)
        for parent, offset in parents[resolved]:
            depths[parent] = max(depths[parent], offset + max(0, depths[resolved]))
            remaining[parent] -= 1
            if remaining[parent] == 0:
                ready.append(parent)
    return excessive
