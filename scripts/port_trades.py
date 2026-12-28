"""Survey merchant factory operands without loading classes or inferring registration."""

import argparse
import hashlib
import json
import re
import tomllib
from pathlib import Path

import port_wanderer
from port_classfile import class_members, factory_inputs
from port_crafting import item
from port_hooks import aliases
from port_items import Registrations, method_groups
from port_jar import Release, changed_files, decode, safe_path, write_files

OUTPUT = "src/release_trades.rs"
TRADES = "net/minecraft/world/entity/npc/VillagerTrades"
PROFESSION = "net/minecraft/world/entity/npc/VillagerProfession"
OFFERS = f"()L{TRADES}$ItemListing;"
LAMBDA = "(Lnet/minecraft/world/entity/Entity;Lnet/minecraft/util/RandomSource;)Lnet/minecraft/world/item/trading/MerchantOffer;"
ADD = port_wanderer.ADD
GUARDED_EVENTS = {
    port_wanderer.EVENT: port_wanderer.OPERATION,
    port_wanderer.NEO + "event/village/VillagerTradesEvent": "moddedmc:villager_trades.register",
}
BUY = (TRADES + "$EmeraldForItems", "<init>", "(Lnet/minecraft/world/level/ItemLike;III)V")


def listing(methods, body, i):
    # A captured supplier can depend on the event or the entity. Follow only a
    # static, uncaptured ItemListing returning a single literal expression.
    op = body[i - 1]
    if op[:4] != ("LAMBDA", "getOffer", OFFERS, "STATIC"):
        return factory_inputs(body, i)[1]
    code = methods.get(op[4:], ())
    if op[6] == LAMBDA and code and code[0] == ("STATIC",) and code[-1] == ("ARETURN",):
        start, value = factory_inputs(code, len(code) - 1)
        if start == 1:
            return dict(value, factory=op[4:])
    raise ValueError("dynamic or missing offer body")


def events():
    return {k: group["candidate"] for k, group in aliases().items()
            if group["candidate"] in {"moddedmc:villager_trades.register", "moddedmc:wandering_trades.register"}}


def survey(methods):
    targets = {f"(L{event};)V": candidate for event, candidate in events().items()}
    guarded = {f"(L{event};)V" for event in GUARDED_EVENTS}
    for (owner, name, desc), body in sorted(methods.items()):
        if desc not in targets:
            continue
        adds = []
        for i, op in enumerate(body):
            if op == ADD:
                try:
                    adds.append(dict(instruction=i, **listing(methods, body, i)))
                except ValueError as error:
                    adds.append(dict(instruction=i, review=str(error)))
        result = dict(handler=f"{owner}.{name}{desc}", candidate=targets[desc], additions=adds,
                      method_sha256=hashlib.sha256(json.dumps(body, separators=(",", ":")).encode()).hexdigest())
        if any("?" in op or "TEXT" in op for op in body):
            del result["method_sha256"]
            result["review"] = "Incomplete method evidence."
        elif not adds:
            result["review"] = "No direct listing. Check helpers, guards or unsupported bytecode."
        if desc in guarded and "method_sha256" in result:
            try:
                _, field = port_wanderer.config_gate(body)
                result["config_guard"] = dict(field=field, requires=True)
            except ValueError as error:
                result["guard_review"] = str(error)
        if desc == f"(L{port_wanderer.EVENT};)V":
            try:
                if "method_sha256" not in result:
                    raise ValueError("incomplete method evidence")
                result["fixed_sales"] = port_wanderer.fixed_sales(body)
            except ValueError as error:
                result["sales_review"] = str(error)
        yield result


def scan(jar, *, expected=None):
    reader = Registrations()
    reader.markers = tuple(event.encode() for event in events())
    release = Release(jar, reader, normalize=False)
    versioned = class_members(release.hashes).numeric_shadows
    if expected and release.sha256 != expected:
        raise ValueError("release changed during trade analysis")
    methods = next(method_groups([reader], "--tables"))
    offers = list(survey(methods))
    for entry in offers:
        if entry["handler"].split(".", 1)[0] in versioned:
            # The registration reader sees only the base class. Do not allow
            # its digest to authorize a native binding for a shadowed handler.
            if entry.pop("method_sha256", None):
                reason = "Review version-specific merchant handler."
                if previous := entry.get("review"):
                    reason = f"{previous} {reason}"
                entry["review"] = reason
            if entry.pop("config_guard", None):
                entry["guard_review"] = "review version-specific merchant handler"
            if entry.pop("fixed_sales", None):
                entry["sales_review"] = "review version-specific merchant handler"
    return dict(sha256=release.sha256, offers=offers), methods


def sales_receipt(report):
    """Stable static evidence only. An event-compatible method is not a subscriber."""
    return dict(sha256=report["sha256"], handlers={
        row["handler"]: dict(method_sha256=row["method_sha256"], **row["fixed_sales"])
        for row in report["offers"] if "fixed_sales" in row
    })


def routing(entry, body, add):
    """Prove the enum comparison and event list feeding the observed List.add."""
    event = entry["handler"].rsplit("(L", 1)[-1].removesuffix(";)V")
    receiver = ("LOAD", "0" if body[0] == ("STATIC",) else "1")
    end = str(len(body) - 2)  # Table branch targets skip the STATIC/INSTANCE header.
    start, _ = factory_inputs(body, add)
    prefix = body[1:start]
    if len(prefix) < 9 or body[add + 1:] != [("POP",), ("RETURN",)]:
        raise ValueError("review trade control flow")
    call = prefix[1][0]
    profession = prefix[2]
    if (call not in {"INVOKEINTERFACE", "INVOKEVIRTUAL"} or prefix[0] != receiver
            or prefix[1] != (call, event, "getType", f"()L{PROFESSION};")
            or profession[:2] != ("GETSTATIC", PROFESSION) or profession[3] != f"L{PROFESSION};"
            or not re.fullmatch("[A-Z_]+", profession[2]) or prefix[3] != ("IF_ACMPNE", end)):
        raise ValueError("review profession guard")
    pos = 4
    while (pos + 7 <= len(prefix) and prefix[pos][0] == "GETSTATIC" and prefix[pos][3] == "Z"
           and prefix[pos + 1] == ("IFEQ", end)):
        pos += 2
    prefix = prefix[pos:]
    if len(prefix) == 7 and prefix[5][0] == "STORE" and prefix[6] == ("LOAD", prefix[5][1]):
        prefix = prefix[:5]
    levels = "it/unimi/dsi/fastutil/ints/Int2ObjectMap"
    if (len(prefix) != 5 or prefix[0] != receiver or prefix[1] != (call, event, "getTrades", f"()L{levels};")
            or prefix[2][0] != "INT" or not 1 <= int(prefix[2][1]) <= 5
            or prefix[3] != ("INVOKEINTERFACE", levels, "get", "(I)Ljava/lang/Object;")
            or prefix[4] != ("CHECKCAST", "java/util/List")):
        raise ValueError("review trade level and destination")
    return profession[2].lower(), int(prefix[2][1])


def fixed(source, entry, body):
    """Only reviewed direct purchases lower to native data. Rust still owns registration and gates."""
    if (entry.get("method_sha256") != source["method_sha256"]
            or entry["candidate"] != "moddedmc:villager_trades.register"):
        raise ValueError("review missing or changed villager trade handler")
    offers = entry["additions"]
    if len(offers) != 1 or offers[0].get("call") != BUY or "factory" in offers[0]:
        raise ValueError("expected one direct EmeraldForItems listing")
    field, count, uses, xp = offers[0]["arguments"]
    if field != dict(field=(*source["field"].rsplit(".", 1), "Lnet/minecraft/world/item/Item;")):
        raise ValueError("review changed item field")
    profession, level = routing(entry, body, offers[0]["instruction"])
    if not 1 <= count <= 64 or not 1 <= uses < 2**31 or not 1 <= xp < 2**31:
        raise ValueError("review offer bounds")
    return dict(profession=profession, level=level, item=source["item"], count=count, max_uses=uses, xp=xp)


def select(report, methods, policy):
    if not isinstance(policy, dict) or not 1 <= len(policy) <= 128:
        raise ValueError("expected reviewed trade bindings")
    entries = {row["handler"]: row for row in report["offers"]}
    bodies = {f"{o}.{n}{d}": code for (o, n, d), code in methods.items()}
    result, used = {}, set()
    for name, source in sorted(policy.items()):
        if (not re.fullmatch("[A-Z][A-Z_0-9]{0,62}", name)
                or not isinstance(source, dict) or set(source) != {"handler", "field", "method_sha256", "item"}
                or not all(isinstance(v, str) and 0 < len(v) <= 1024 for v in source.values())
                or not re.fullmatch(r"[0-9a-f]{64}", source["method_sha256"])
                or not re.fullmatch(r"[\w$/]+\.[\w$]+", source["field"], re.ASCII)
                or item(source["item"]).startswith("minecraft:")):
            raise ValueError("expected a constant, JVM handler, item field, custom item and method hash")
        handler = source["handler"]
        if handler not in entries or handler in used:
            raise ValueError(f"{name}: missing or duplicate trade handler")
        used.add(handler)
        result[name] = fixed(source, entries[handler], bodies[handler])
    return result


def check(row, selected, policy, hooks):
    """Validate the port's wiring too, not just the numeric fixture values."""
    from port_trade_checks import validated
    name, _, trade = validated(row)
    wanted = {k: v for k, v in trade.items() if k not in {"config", "carrier"}}
    matches = [key for key, value in selected.items() if value == wanted]
    if len(matches) != 1:
        raise ValueError("fixture does not match one reviewed trade")
    handler = policy[matches[0]]["handler"]
    action = hooks.get(handler) if isinstance(hooks, dict) else None
    scenarios = action.get("scenarios") if isinstance(action, dict) else None
    expected = [name, name + "-disabled"] if "config" in trade else [name]
    if (not isinstance(scenarios, list) or not all(isinstance(s, str) for s in scenarios)
            or sorted(scenarios) != expected):
        raise ValueError(f"{handler}: review linked trade scenarios")


def module(selected):
    lines = ["// Generated by scripts/port_trades.py from reviewed EmeraldForItems offers.",
             "use moddedmc_api::villager_trades::Trade;", ""]
    for name, trade in selected.items():
        lines.extend([f"pub(crate) const {name}: Trade<'static> = Trade {{",
                      f'    profession: "{trade["profession"]}",',
                      f'    level: {trade["level"]},',
                      f'    cost: "{trade["item"]}",',
                      f'    cost_count: {trade["count"]},',
                      '    result: "minecraft:emerald",',
                      "    result_count: 1,",
                      f'    max_uses: {trade["max_uses"]},',
                      f'    xp: {trade["xp"]},',
                      "    price_multiplier: 0.05,",
                      "};", ""])
    return "\n".join(lines).encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--port", type=Path, help="verify a port's reviewed trade-rules.json")
    parser.add_argument("--check", type=Path, help="also verify the local trade scenario fixture")
    parser.add_argument("--write", action="store_true", help="create the initial reviewed module")
    parser.add_argument("--check-sales", type=Path, help="check a reviewed static wandering-trade receipt")
    args = parser.parse_args()
    if args.check_sales and (args.port or args.check or args.write):
        parser.error("--check-sales only verifies static survey evidence")
    if (args.check or args.write) and not args.port:
        parser.error("expected --port")
    try:
        report, methods = scan(args.jar)
        if args.check_sales:
            receipt, _ = decode(safe_path(args.check_sales).read_bytes(), args.check_sales)
            actual = sales_receipt(report)
            if (not actual["handlers"] or not isinstance(receipt, dict)
                    or json.dumps(actual, sort_keys=True) != json.dumps(receipt, sort_keys=True)):
                raise ValueError("review changed static wandering-trade evidence")
            print(f"{sum(len(row['offers']) for row in actual['handlers'].values())} static wandering sales verified")
            return 0
        if not args.port:
            print(json.dumps(report, indent=2))
            return 0
        rules = safe_path(args.port / "trade-rules.json")
        policy, _ = decode(rules.read_bytes(), rules)
        selected = select(report, methods, policy)
        if args.check:
            bindings = safe_path(args.port / "hook-checks.json")
            hooks, _ = decode(bindings.read_bytes(), bindings)
            check(tomllib.loads(safe_path(args.check).read_text(encoding="utf-8-sig")), selected, policy, hooks)
        changed = changed_files({args.port / OUTPUT: module(selected)}, {}, args.write)
        if args.write:
            write_files(changed)
        print(f"{len(selected)} reviewed offers; {len(changed)} module changes")
        return int(not args.write and bool(changed))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
