"""Join direct goal calls to reviewed, zero-argument decisions on their registered mob."""

from collections import defaultdict
import re


MARKERS = {"<goalCalls>", "<implementsGoal>", "<goalDecision>"}
PREDICATE = "fn(moddedmc_api::content::World<'_>, moddedmc_api::entities::Entity<'_>) -> bool"


def attach(classes, methods, hashes):
    """The helper SHA and the review establish the receiver. Never guess from a method name."""
    calls = defaultdict(lambda: defaultdict(set))
    for (helper, name, caller), body in methods.items():
        if name != "<goalCalls>":
            continue
        for _, interface, method, descriptor in body:
            calls[helper][interface, method + descriptor].add(caller)
    for owner, rows in classes.items():
        for row in rows:
            if "literal" not in row:
                continue
            choices = {}
            for (interface, signature), callers in sorted(calls.get(row["constructor"], {}).items()):
                if (owner, "<implementsGoal>", interface) not in methods:
                    continue
                call = f"{interface}.{signature}"
                info = choices[call] = dict(callers=sorted(callers))
                body = methods.get((owner, "<goalDecision>", signature))
                if body and body[0][0] == "INT":
                    literal = int(body[0][1])
                    info["value"] = bool(literal) if signature.endswith("()Z") else literal
                elif body and (digest := hashes.get(("class", owner + ".class"))):
                    info.update(review="requires a reviewed implementation", sha256=digest)
                else:
                    info["review"] = "no direct implementation"
            if choices:
                row["dispatch"] = choices


def draft(calls):
    """Offer the observed bounds. The reviewer chooses the typed argument order."""
    keys = {key for call in calls for key in call.get("dispatch", {})}
    if not keys or any(call.get("dispatch", {}).keys() != keys for call in calls):
        return []
    slots = []
    for key in sorted(keys):
        slot = dict(call=key)
        if key.endswith("()I"):
            values = [c["dispatch"][key]["value"] for c in calls if "value" in c["dispatch"][key]]
            if not values:
                return []
            slot["range"] = [min(values), max(values)]
        slots.append(slot)
    return slots


def check(spec):
    """Each decision is one typed operand. Predicates can delegate to an owned Rust function."""
    slots = spec.get("dispatch", [])
    if not isinstance(slots, list) or len(slots) > 8:
        raise ValueError("expected up to eight goal decisions")
    names = set()
    for entry in slots:
        call = entry.get("call") if isinstance(entry, dict) else None
        if (not isinstance(call, str) or not re.fullmatch(r"[A-Za-z0-9_$/]+\.[A-Za-z0-9_$]+\(\)[ZI]", call)
                or call in names):
            raise ValueError("invalid or duplicate goal decision")
        names.add(call)
        if call.endswith("()I"):
            bounds = entry.get("range")
            if (entry.keys() != {"call", "range"} or not isinstance(bounds, list) or len(bounds) != 2
                    or not all(type(n) is int for n in bounds) or not -(2**31) <= bounds[0] <= bounds[1] < 2**31):
                raise ValueError(f"{call}: review the integer bounds")
            continue
        callbacks = entry.get("callbacks", {})
        if (entry.keys() - {"call", "callbacks"} or not isinstance(callbacks, dict)
                or callbacks.keys() - set(spec["species"])):
            raise ValueError(f"{call}: invalid goal callbacks")
        for binding in callbacks.values():
            if (not isinstance(binding, dict) or binding.keys() != {"rust", "sha256"}
                    or not isinstance(binding["rust"], str)
                    or not re.fullmatch(r"crate(?:::[A-Za-z_][A-Za-z0-9_]*)+", binding["rust"])
                    or not isinstance(binding["sha256"], str) or not re.fullmatch(r"[0-9a-f]{64}", binding["sha256"])):
                raise ValueError(f"{call}: expected a reviewed Rust function and owner digest")


def parameters(kind, row, spec):
    decisions = row.get("dispatch", {})
    slots = spec.get("dispatch", [])
    required = {slot["call"] for slot in slots}
    if required != decisions.keys():
        raise ValueError(f"{kind}: review changed or unbound goal decision {min(required ^ decisions.keys())}")
    values = []
    for slot in slots:
        call = slot["call"]
        evidence = decisions[call]
        value = evidence.get("value")
        binding = slot.get("callbacks", {}).get(kind)
        if binding:
            if binding["sha256"] != evidence.get("sha256") or "value" in evidence:
                raise ValueError(f"{kind}: review changed implementation of {call}")
            values.append(("GoalPredicate", binding["rust"]))
        elif call.endswith("()Z") and type(value) is bool:
            values.append(("GoalPredicate", "|_, _| " + str(value).lower()))
        elif call.endswith("()I") and type(value) is int and slot["range"][0] <= value <= slot["range"][1]:
            values.append(("i32", str(value)))
        else:
            raise ValueError(f"{kind}: {call}: {evidence.get('review', 'outside reviewed bounds')}")
    return values
