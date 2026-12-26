"""Read a bounded set of release classes and optional reverse edges, without loading them."""

from collections import Counter
import zipfile

import port_hooks
from port_classfile import CLASS_OWNER, class_members
from port_context import score
from port_factory_receivers import ClassIndex
from port_jar import Release

VIEW = "--typed-tables"
OP_WINDOW = 24


def owners_for(names, tokens, handlers, owner):
    if owner:
        matches = [name for name in names if name == owner or name.rsplit("/", 1)[-1] == owner]
        if len(matches) != 1:
            raise ValueError("use one exact release class name or internal path. Matches: "
                             + ", ".join(sorted(matches)[:6]))
        return matches
    linked = {site.partition(".")[0] for site in handlers}
    ranked = []
    for name in names:
        leaf = name.rsplit("/", 1)[-1]
        weight = score(tokens, leaf)
        if weight or name in linked:
            ranked.append((name not in linked, -weight, "/client/" in name, "$" in leaf, len(leaf), name))
    return [row[-1] for row in sorted(ranked)]


def calls(body):
    for op in body:
        if len(op) == 4 and op[0].startswith("INVOKE"):
            yield op[1] + "." + op[2] + op[3]
        elif len(op) == 7 and op[0] == "LAMBDA":
            yield op[4] + "." + op[5] + op[6]


def method_window(methods, method, offset):
    candidates = [(name + desc, ops) for (_, name, desc), ops in methods
                  if method in (name, name + desc)]
    if len(candidates) != 1:
        raise ValueError("select one exact method, including its descriptor for overloads. Matches: "
                         + ", ".join(sig for sig, _ in candidates[:6]))
    signature, body = candidates[0]
    if not body or body[0] not in (("INSTANCE",), ("STATIC",)):
        return dict(signature=signature, unavailable="no normalized body (abstract, native or exception handlers)")
    # The leading static/instance tag has no instruction index. Branch destinations do.
    ops = body[1:]
    if offset >= len(ops):
        raise ValueError(f"operation offset outside this method ({len(ops)} operations)")
    rows = []
    for pc, op in enumerate(ops[offset:offset + OP_WINDOW], offset):
        # Do not copy arbitrary archive text into the agent's instructions.
        value = op[0] if op[0] in ("STRING", "CONCAT") else " ".join(op)
        rows.append([pc, value[:384]])
    return dict(signature=signature, dispatch=body[0][0], operations=len(ops),
                opaque=sum("?" in op or op[0] == "TEXT" for op in ops),
                window=rows, next_offset=offset + len(rows) if offset + len(rows) < len(ops) else None)


def reverse_edges(port, path, digest, target, limit):
    row, = port_hooks.scan([dict(port=str(port), jar=str(path))], trace={0})
    if row["sha256"] != digest:
        raise ValueError("release changed during caller analysis")
    links = row["links"]
    readers = {ref[1:] for ref in links.get(target, ()) if ref.startswith("<")}
    callers = sorted(site for site, refs in links.items() if target in refs)
    writers = sorted((ref[1:], site) for site, refs in links.items() for ref in refs
                     if ref.startswith(">") and ref[1:] in readers)
    return dict(callers=callers[:limit], caller_count=len(callers), field_writers=writers[:limit],
                field_writer_count=len(writers), review_count=len(row["review"]),
                graph_truncated=any("truncated" in issue for issue in row["review"]))


def evidence(port, path, tokens, handlers, pin, args):
    members = Release.members(path)
    if any(name.startswith("/") or ".." in name.split("/") for _, name in members.hashes):
        raise ValueError(f"{path.name}: invalid release member path")
    classes = class_members(members.hashes)
    names = {p[:-6] for p in classes.paths if p.endswith(".class") and len(p) <= 518
             and CLASS_OWNER.fullmatch(p[:-6]) and not p.startswith("META-INF/")}
    limit = args.limit
    ranked = owners_for(names, tokens, handlers, args.owner)
    chosen = ranked[:min(6, limit)]
    report = dict(sha256=members.sha256, lock="absent" if not pin else "matches" if members.sha256 == pin else "differs",
                  nested=sum(k == "nested" for k, _ in members.hashes), matching_classes=len(ranked),
                  owners=ranked[:limit])
    if pin and pin != members.sha256:
        report["expected_sha256"] = pin
    if not chosen:
        report["gap"] = "no matching class name. Check dependencies and the release hooks"
        return report
    with zipfile.ZipFile(path) as archive:
        index = ClassIndex(archive, members.hashes, {VIEW: "<type>"})
        index.add(chosen)
    skipped = sorted(set(chosen) - index.readable)
    if skipped:
        report["versioned_or_oversized"] = skipped
    table = index.tables[VIEW]
    parents = {owner: desc for owner, name, desc in table if name == "<type>"}
    report["superclasses"] = parents
    methods = [(key, body) for key, body in table.items() if key[2].startswith("(")]
    if args.method:
        detail = report["method"] = method_window(methods, args.method, args.offset)
        methods = [(key, body) for key, body in methods if key[1] + key[2] == detail["signature"]]
        if args.callers:
            report["graph"] = reverse_edges(port, path, members.sha256,
                                            chosen[0] + "." + detail["signature"], limit)
    aliases = port_hooks.aliases()
    related, ranked_methods = Counter(), []
    for (owner, name, desc), body in methods:
        signature = name + desc
        site = owner + "." + signature
        override = aliases.get(parents.get(owner, "") + "." + signature)
        candidates = set()
        if override and override["kind"] == "override":
            candidates.add(override["candidate"])
        refs = list(calls(body))
        for ref in refs:
            target = ref.partition(".")[0]
            if target in names and target not in chosen:
                related[target] += 1
            if ref in port_hooks.BODY_EFFECTS:
                candidates.add(port_hooks.BODY_EFFECTS[ref])
        weight = 10 * score(tokens, name) + 2 * score(tokens, owner.rsplit("/", 1)[-1])
        weight += score(tokens, " ".join(op[2] for op in body if len(op) == 4)[:4096])
        rank = (site not in handlers, -weight, name.startswith("<"), -len(body), site)
        local = list(dict.fromkeys(ref for ref in refs if ref.partition(".")[0] in names))
        entry = dict(site=site, local_calls=local[:3], call_count=len(local))
        if candidates:
            entry["sdk_candidates"] = sorted(candidates)[:limit]
        ranked_methods.append((rank, entry))
    report.update(method_count=len(methods), methods=[item for _, item in sorted(ranked_methods)[:limit]],
                  referenced_classes=[name for name, _ in related.most_common(limit)])
    return report
