"""Read a bounded set of release classes and optional reverse edges, without loading them."""

from collections import Counter, defaultdict, deque
from heapq import nsmallest
from itertools import chain
import re
import zipfile

import port_hooks
from port_classfile import CLASS_OWNER, class_members, control_reachable, owner_method_items, reuse_registration_process
from port_context import score
from port_factory_receivers import ClassIndex
from port_jar import Release, ReleaseMembers

VIEW = ("--typed-tables", "--private-members")
OP_WINDOW = 24
MAX_CLASSES = 12
MAX_METHODS = 32
MAX_EDGES = 256
ARRAY_WRITES = {"AASTORE", "BASTORE", "CASTORE", "DASTORE", "FASTORE", "IASTORE", "LASTORE", "SASTORE"}
NUMBERS = {"INT", "LONG", "FLOAT", "DOUBLE"}
ARITHMETIC = re.compile(r"[IFLD](?:ADD|SUB|MUL|DIV|REM|AND|OR|XOR|SHL|SHR|USHR|CMP[LG]?)")
# Unlike typed tables, the hook reader's trace can include raw classfile names.
TRACE_SYMBOL = re.compile(r"[A-Za-z0-9_$/.<>();:\[\]-]{1,1024}")


def behavior_class(leaf):
    return leaf.startswith("Entity") or leaf.endswith(("Block", "Entity", "Item", "Handler", "Behaviour",
                                                       "Behavior", "Goal", "Worker"))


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
            ranked.append((name not in linked, -weight, "/client/" in name, "$" in leaf,
                           not behavior_class(leaf), len(leaf), name))
    return [row[-1] for row in sorted(ranked)]


def call_sites(body, first=()):
    for pc in chain(first, range(len(body) - 1)):
        op = body[pc + 1]
        if len(op) == 4 and op[0].startswith("INVOKE"):
            yield pc, op[0], op[1:]
        elif len(op) == 7 and op[0] == "LAMBDA":
            yield pc, "LAMBDA " + op[3], op[4:]


def method_site(key):
    owner, name, desc = key
    return owner + "." + name + desc


def calls(body):
    return (method_site(key) for _, _, key in call_sites(body))


def activity(body):
    """Index instruction sites, without claiming reachability or attributing effects to a call."""
    writes, effects, branches = defaultdict(list), defaultdict(list), []
    for pc, op in enumerate(body[1:]):
        kind = op[0]
        if kind in {"PUTFIELD", "PUTSTATIC"} or kind in ARRAY_WRITES:
            writes[op].append(pc)
        elif kind.startswith(("IF", "GOTO")) or kind.endswith("SWITCH"):
            branches.append(pc)
        elif len(op) == 4 and kind.startswith("INVOKE"):
            discarded = pc + 2 < len(body) and body[pc + 2][0] in {"POP", "POP2"}
            if op[3].endswith(")V") or discarded or method_site(op[1:]) in port_hooks.BODY_EFFECTS:
                effects[op].append(pc)
    return writes, effects, branches


def brief(op):
    if len(op) == 4:
        return (op[1].rsplit("/", 1)[-1] + "." + op[2])[:120]
    if op[0] == "INSTANCEOF":
        return "INSTANCEOF " + op[1].rsplit("/", 1)[-1][:100]
    return op[0]


def adjacent(body, pc):
    """Show up to three preceding operations, not a reconstructed stack expression."""
    parts = []
    for op in reversed(body[max(1, pc - 2):pc + 1]):
        kind = op[0]
        if kind in NUMBERS:
            parts.append(" ".join(op))
        elif kind == "ACONST_NULL" or ARITHMETIC.fullmatch(kind):
            parts.append(kind)
        elif kind.startswith(("GET", "INSTANCEOF")) or (kind.startswith("INVOKE") and not op[-1].endswith(")V")):
            parts.append(brief(op))
        else:
            break
    return " after " + " ".join(reversed(parts))[:200] if parts else ""


def landmarks(body, limit=0, *, branch_sites=False, focus=None):
    """Use the window's zero-based instruction numbers throughout the method."""
    if not body or body[0] not in (("STATIC",), ("INSTANCE",)):
        return dict(unavailable=True)
    writes, effects, branches = activity(body)
    result = dict(operations=len(body) - 1)
    if opaque := sum("?" in op or op[0] in {"TEXT", "JSR", "JSR_W", "RET", "RET_W"} for op in body):
        result["opaque"] = opaque
    for label, sites in (("write", writes), ("effect_candidate", effects)):
        if not sites:
            continue
        result[label + "_count"] = sum(map(len, sites.values()))
        if not limit:
            continue
        if focus is not None:
            pcs = nsmallest(limit, chain.from_iterable(sites.values()), key=lambda pc: abs(pc - focus))
        else:
            # Sample distinct operations. Keep frequent state transitions and exact SDK leads.
            ranked = nsmallest(limit, sites, key=lambda op: (
                sites is effects and method_site(op[1:]) not in port_hooks.BODY_EFFECTS,
                sites is effects and op[2] == "<init>", -len(sites[op]), sites[op][0]))
            pcs = [sites[op][0] for op in ranked]
            if sites is writes:
                pcs.extend(sites[op][-1] for op in ranked if len(sites[op]) > 1)
        result[label + "s"] = {pc: brief(body[pc + 1]) + (adjacent(body, pc) if sites is writes else "")
                               for pc in sorted(pcs[:limit])}
    if branches:
        result["branch_count"] = len(branches)
    if branches and branch_sites:
        def priority(pc):
            if focus is not None:
                return 0, abs(pc - focus)
            op = body[pc + 1]
            if op[0].endswith("SWITCH"):
                return 0, 0
            target = int(op[1])
            if op[0].startswith("GOTO"):
                return (4 if target <= pc else 5), -abs(target - pc)
            # Prefer guards spanning a whole window and explicit state comparisons.
            distance = abs(target - pc)
            previous = body[pc][0]
            if (previous in NUMBERS or previous == "GETSTATIC") and pc > 1 and body[pc - 1][0].startswith("GET"):
                return 1, -distance
            return (2 if distance >= OP_WINDOW and previous != "LOAD" else 3), -distance

        sample = result["branches"] = {}
        for pc in sorted(nsmallest(limit, branches, key=priority)):
            op = body[pc + 1]
            value = " ".join(op[:2])
            if op[0].endswith("SWITCH"):
                value = f"{op[0]} default {op[1]} ({len(op[2:]) // 2} cases)"
            if not op[0].startswith("GOTO"):
                value += adjacent(body, pc)
            sample[pc] = value
    return result


def method_window(methods, method, offset, limit, tokens):
    candidates = [(name + desc, ops) for (_, name, desc), ops in methods
                  if method in (name, name + desc)]
    if len(candidates) != 1:
        raise ValueError("select one exact method, including its descriptor for overloads. Matches: "
                         + ", ".join(sig for sig, _ in candidates[:6]))
    signature, body = candidates[0]
    # Rank actual member operands only. A topic buried late in a long method
    # should still get a helper slot without expanding the graph budget.
    hits = []
    if tokens:
        for pc, op in enumerate(body[1:]):
            if op[0] == "LAMBDA":
                op = ("LAMBDA", *op[4:])
            if (len(op) == 4 and op[0].startswith(("INVOKE", "GET", "PUT", "LAMBDA"))
                    and (weight := score(tokens, op[2]))):
                hits.append((-weight, abs(pc - offset), pc, op[0] + " " + brief(op)))
    matches = {pc: text for _, _, pc, text in nsmallest(limit, hits)}
    summary = landmarks(body, limit, branch_sites=True, focus=offset or next(iter(matches), None))
    if "unavailable" in summary:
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
    summary.setdefault("opaque", 0)
    if tokens:
        summary.update(topic_sites=matches, topic_site_count=len(hits))
    return dict(signature=signature, dispatch=body[0][0],
                window=rows, next_offset=offset + len(rows) if offset + len(rows) < len(ops) else None,
                **summary)


def local_refs(body, trace, first):
    yield from call_sites(body, first)
    # Exception handlers and unsupported bootstrap instructions can hide a
    # symbolic reference. The trace cannot supply a PC or prove invocation.
    if trace and any("?" in op for op in body):
        for ref in trace:
            if ref.startswith(("<", ">")) or not TRACE_SYMBOL.fullmatch(ref):
                continue
            owner, _, signature = ref.partition(".")
            name, sep, desc = signature.partition("(")
            if sep:
                yield None, "reference", (owner, name, sep + desc)


def declaration(index, names, ref, limits):
    """Find a symbolic declaration, never choose a runtime override."""
    owner, name, desc = ref
    table = index.tables[VIEW]
    seen = set()
    while owner in names and owner not in seen:
        seen.add(owner)
        if owner not in index.loaded:
            if len(index.loaded) == index.max_classes:
                limits.add("classes")
                return
            index.add([owner])
        key = owner, name, desc
        if key in table:
            # A declaration with no readable body still shadows its parent.
            return key
        if name.startswith("<"):
            return
        owner = next((key[2] for key, _ in owner_method_items(table, owner, "<type>")), None)


def helper_work(index, names, root, links, tokens, limit, first):
    """Bound discovery independently of display size, then order the selected dependencies."""
    table = index.tables[VIEW]
    graph, via, depth = {root: []}, {}, {root: 0}
    limits, unresolved = set(), set()
    pending = deque([root])
    edges = 0
    while pending:
        source = pending.popleft()
        seen = set()
        for pc, kind, ref in local_refs(table[source], links.get(method_site(source)), first if source == root else ()):
            if ref[0] not in names or ref in seen:
                continue
            if edges >= MAX_EDGES:
                limits.add("edges")
                pending.clear()
                break
            seen.add(ref)
            edges += 1
            target = declaration(index, names, ref, limits)
            if target is None:
                unresolved.add(ref)
                continue
            if target not in graph:
                if len(graph) >= MAX_METHODS:
                    limits.add("methods")
                    continue
                graph[target] = []
                via[target] = source, pc, kind, ref[0]
                depth[target] = depth[source] + 1
                pending.append(target)
            if target not in graph[source]:
                graph[source].append(target)

    # Keep the path to each chosen helper. Prefer nearby state changes and
    # nontrivial calls over filling the display with small accessors.
    summaries = {key: landmarks(table[key], 1) for key in via}

    def rank(key):
        info = summaries[key]
        substantial = "writes" in info or "branch_count" in info or info.get("effect_candidate_count", 0) > 1
        source, pc, _, _ = via[key]
        return (source != root or pc not in first, -score(tokens, key[1]), key[1] == "<init>",
                not substantial, depth[key], -len(table[key]))

    shown = {root}
    for key in sorted(via, key=rank):
        path = []
        while key not in shown:
            path.append(key)
            key = via[key][0]
        if len(path) + len(shown) <= limit + 1:
            shown.update(path)
        if len(shown) == limit + 1:
            break
    # A callee's reachable set is a strict subset of the caller's, except
    # inside a cycle. Ties retain breadth-first discovery order.
    reach = {key: control_reachable(graph, key) for key in graph}
    cyclic = {key for key in graph if any(key in reach[child] for child in graph[key])}
    ordered = sorted((key for key in via if key in shown), key=lambda key: len(reach[key]))
    ids = {key: i for i, key in enumerate([root, *ordered])}
    rows = []
    for key in ordered:
        source, pc, kind, owner = via[key]
        if kind == "INVOKEVIRTUAL" and (key[0], "<private>", key[1] + key[2]) in table:
            kind = "private"
        row = dict(id=ids[key], site=method_site(key), caller=ids[source], via=kind)
        if pc is not None:
            row["at"] = pc
        if owner != key[0]:
            row["symbolic_owner"] = owner
        if key in cyclic:
            row["cycle"] = True
        needs = sorted(ids[child] for child in graph[key] if child in shown)
        if needs:
            row["needs"] = needs
        if len(needs) < len(graph[key]):
            row["other_dependencies"] = len(graph[key]) - len(needs)
        row.update(summaries[key])
        rows.append(row)
    work = dict(helpers_first=rows, helper_count=len(via), unresolved_count=len(unresolved),
                omitted=len(via) - len(rows), truncated=bool(limits) or len(via) > len(rows))
    if count := sum("unavailable" in summary for summary in summaries.values()):
        work["unavailable_count"] = count
    if cyclic:
        work["cycle_methods"] = len(cyclic)
    if limits:
        work["limits"] = sorted(limits)
    if unavailable := index.loaded - index.readable:
        work["versioned_or_oversized"] = sorted(unavailable)[:limit]
    return work


def reverse_edges(row, target, body, limit):
    links = row["links"]
    readers = {ref[1:] for ref in links.get(target, ()) if ref.startswith("<") and TRACE_SYMBOL.fullmatch(ref)}
    # A long method can outgrow the hook reader's per-method link budget.
    readers.update(f"{op[1]}.{op[2]}:{op[3]}" for op in body if op[0] in ("GETFIELD", "GETSTATIC") and "?" not in op)
    callers, writers = [], []
    hidden = 0
    for site, refs in links.items():
        fields = [ref[1:] for ref in refs if ref.startswith(">") and ref[1:] in readers]
        if not fields and target not in refs:
            continue
        if not TRACE_SYMBOL.fullmatch(site):
            hidden += 1
            continue
        if target in refs:
            callers.append(site)
        writers.extend((field, site) for field in fields)
    callers.sort()
    owner = target.partition(".")[0]
    # Show other gameplay writers before self-writes and registry initializers.
    writers.sort(key=lambda pair: (".<clinit>" in pair[1], pair[1] == target,
                                   ".<init>" in pair[1], pair[0].partition(".")[0] != owner, pair))
    return dict(callers=callers[:limit], caller_count=len(callers), field_writers=writers[:limit],
                field_writer_count=len(writers), review_count=len(row["review"]) + hidden,
                graph_truncated=bool(hidden) or any("truncated" in issue for issue in row["review"]))


def evidence(port, path, tokens, handlers, pin, args):
    if args.callers:
        trace, = port_hooks.scan([dict(port=str(port), jar=str(path))], trace={0}, include_members=True)
        members = ReleaseMembers(path, trace["sha256"], trace.pop("members"))
    else:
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
    with zipfile.ZipFile(path) as archive, reuse_registration_process():
        index = ClassIndex(archive, members.hashes, {VIEW: "<type>"}, max_classes=MAX_CLASSES)
        index.add(chosen)
        skipped = sorted(set(chosen) - index.readable)
        if skipped:
            report["versioned_or_oversized"] = skipped
        table = index.tables[VIEW]
        parents = {owner: desc for owner, name, desc in table if name == "<type>"}
        report["superclasses"] = parents
        methods = [(key, body) for key, body in table.items() if key[2].startswith("(")]
        if args.method:
            query = tokens if getattr(args, "topic", "") else {}
            detail = report["method"] = method_window(methods, args.method, args.offset, limit, query)
            methods = [(key, body) for key, body in methods if key[1] + key[2] == detail["signature"]]
            root, body = methods[0]
            first = list(detail.get("topic_sites", ()))
            if args.offset:
                first.extend(pc for pc, _ in detail.get("window", ()))
            links = trace["links"] if args.callers else {}
            report["work"] = helper_work(index, names, root, links, query, limit, first)
            if args.callers:
                report["graph"] = reverse_edges(trace, method_site(root), body, limit)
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
        leaf = owner.rsplit("/", 1)[-1]
        # A repeated class noun in an accessor isn't a second topic match.
        title = leaf + " " + name
        weight = score(tokens, title)
        operands = score(tokens, title + " " + " ".join(op[2] for op in body if len(op) == 4)[:4096])
        rank = (site not in handlers, -weight, "/client/" in owner, not behavior_class(leaf),
                name.startswith(("<", "lambda$")), not candidates, -operands, -len(body), site)
        local = list(dict.fromkeys(ref for ref in refs if ref.partition(".")[0] in names))
        entry = dict(site=site, local_calls=local[:3], call_count=len(local))
        if candidates:
            entry["sdk_candidates"] = sorted(candidates)[:limit]
        ranked_methods.append((rank, entry, body))
    best = []
    for _, entry, body in sorted(ranked_methods)[:limit]:
        if not args.method:
            entry.update(landmarks(body))
        best.append(entry)
    report.update(method_count=len(methods), methods=best,
                  referenced_classes=[name for name, _ in related.most_common(limit)])
    return report
