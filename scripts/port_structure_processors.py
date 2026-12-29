"""Raw Jigsaw structure processor and weighted-list admission helpers."""

from port_structure_metadata import MAX_NATIVE_I32, entries, key, native_i32, obj

# Bound recursive native RawProcessor conversion, cap collection and execution.
# A small chain leaves headroom for the existing nested IntProvider budget and
# serde_json's normal input nesting limit; this is an importer review bound.
MAX_CAPPED_CHAIN = 16
# The native gravity processor adds column height + offset + template block y
# before its final height check. Use the existing conservative Jigsaw vertical
# review reach for raw offsets, not a native codec limit or full geometry proof.
MAX_STRUCTURE_GRAVITY_OFFSET = 4064
PROCESSORS = {"rule", "block_rot", "block_age", "block_ignore", "gravity", "protected_blocks", "blackstone_replace",
              "jigsaw_replacement", "lava_submerged_block", "capped", "nop"}
PROCESSOR = "worldgen/processor_list"
LOOT = "loot_table"


def weighted(rows, field, *, maximum=150, default=1, total_limit=None, total_label="structure-set",
             total_diagnostic=None):
    total = 0
    for row in entries(rows):
        weight = obj(row).get("weight", default)
        if type(weight) is not int or not 1 <= weight <= maximum:
            raise ValueError("invalid weight")
        if total_limit is not None:
            total += weight
            if total > total_limit:
                raise ValueError(total_diagnostic or f"{total_label} total weight exceeds signed 32-bit range")
        yield row.get(field)


def rule_probability(value, label="rule"):
    # JSON booleans are not serde f32, and NaN fails the range comparison.
    if type(value) not in (int, float) or not 0 <= value <= 1:
        raise ValueError(f"invalid {label} probability")


def rule_state(value):
    """Validate raw state shape without claiming registry/property resolution."""
    if isinstance(value, str):
        key(value)
        return
    state = obj(value)
    ids = [field for field in ("id", "Name") if field in state]
    property_fields = [field for field in ("properties", "Properties") if field in state]
    if len(ids) != 1 or len(property_fields) > 1:
        raise ValueError("ambiguous or missing rule state ID/properties")
    key(state[ids[0]])
    if property_fields:
        properties = obj(state[property_fields[0]])
        if any(not isinstance(value, str) for value in properties.values()):
            raise ValueError("invalid rule state properties")


def rule_test(value):
    predicate = obj(value)
    kind = key(predicate.get("predicate_type"))
    if kind == "minecraft:always_true":
        return
    if kind in ("minecraft:block_match", "minecraft:random_block_match"):
        key(predicate.get("block"))
    elif kind in ("minecraft:blockstate_match", "minecraft:random_blockstate_match"):
        block, state = predicate.get("block"), predicate.get("block_state")
        if (block is None) == (state is None):
            raise ValueError("rule state predicate requires exactly one block or block_state")
        if block is not None:
            key(block)
        else:
            rule_state(state)
    elif kind == "minecraft:tag_match":
        tag = predicate.get("tag")
        key(tag.removeprefix("#") if isinstance(tag, str) else tag)
    else:
        raise ValueError(f"unsupported rule predicate {kind}")
    if kind in ("minecraft:random_block_match", "minecraft:random_blockstate_match"):
        rule_probability(predicate.get("probability"))


def position_rule_test(value):
    predicate = obj(value)
    kind = key(predicate.get("predicate_type"))
    if kind == "minecraft:always_true":
        allowed = {"predicate_type"}
    elif kind in ("minecraft:linear_pos", "minecraft:axis_aligned_linear_pos"):
        allowed = {"predicate_type", "min_dist", "max_dist", "min_chance", "max_chance"}
        if kind == "minecraft:axis_aligned_linear_pos":
            allowed.add("axis")
    else:
        # The native lenient deserializer treats invalid input as an absent
        # predicate (AlwaysTrue). Report the loss rather than certifying it.
        raise ValueError(f"unsupported position rule predicate {kind}")
    # RawPosRuleTest also ignores unknown fields, including misspelled optional
    # bounds/chances. Do not accept a silently defaulted predicate as reviewed.
    if predicate.keys() - allowed:
        raise ValueError("unsupported position rule fields")
    if kind == "minecraft:always_true":
        return
    lower, upper = (predicate.get(field, 0) for field in ("min_dist", "max_dist"))
    if any(type(distance) is not int or not -MAX_NATIVE_I32 - 1 <= distance <= MAX_NATIVE_I32
           for distance in (lower, upper)) or upper - lower > MAX_NATIVE_I32:
        raise ValueError("invalid position rule distance range")
    for field in ("min_chance", "max_chance"):
        rule_probability(predicate.get(field, 0))
    if kind == "minecraft:axis_aligned_linear_pos":
        axis = predicate.get("axis", "y")
        if not isinstance(axis, str) or axis.lower() not in ("x", "y", "z"):
            raise ValueError("invalid position rule axis")


def processor_rule(value):
    rule = obj(value)
    if "input_predicate" not in rule or "output_state" not in rule:
        raise ValueError("rule requires input_predicate and output_state")
    rule_test(rule["input_predicate"])
    rule_state(rule["output_state"])
    if rule.get("location_predicate") is not None:
        rule_test(rule["location_predicate"])
    if rule.get("position_predicate") is not None:
        position_rule_test(rule["position_predicate"])
    if (modifier := rule.get("block_entity_modifier")) is not None:
        action = key(obj(modifier).get("type"))
        if action == "minecraft:append_loot":
            yield LOOT, modifier.get("loot_table")
        elif action not in {"minecraft:clear", "minecraft:passthrough"}:
            raise ValueError(f"review block entity modifier {action}")


def provider_field(row, field, alias):
    fields = [name for name in (field, alias) if name in row]
    if len(fields) != 1:
        raise ValueError(f"integer provider requires exactly one {field}/{alias}")
    return row[fields[0]]


def processor_int_provider(value, depth=0):
    """Trace native IntProvider shapes and refuse unsafe signed draw bounds."""
    if type(value) is int:
        native_i32(value, "processor integer provider")
        return
    if depth >= 32:
        raise ValueError("processor integer provider exceeds nesting limit")
    provider = obj(value)
    # Unlike the processor types, NormalIntProvider supports only namespaced names.
    kind = provider.get("type")
    if not isinstance(kind, str):
        raise ValueError("invalid processor integer provider type")
    if kind == "minecraft:constant":
        native_i32(provider.get("value"), "processor integer constant")
        return
    if kind == "minecraft:weighted_list":
        rows = entries(provider.get("distribution"))
        if not rows:
            raise ValueError("empty processor weighted distribution")
        for child in weighted(rows, "data", maximum=MAX_NATIVE_I32, default=None,
                              total_limit=MAX_NATIVE_I32, total_label="processor integer provider"):
            processor_int_provider(child, depth + 1)
        return
    ranged = {"minecraft:uniform", "minecraft:biased_to_bottom", "minecraft:very_biased_to_bottom",
              "minecraft:clamped", "minecraft:trapezoid", "minecraft:clamped_normal"}
    if kind not in ranged:
        raise ValueError(f"unsupported processor integer provider {kind}")
    low, high = (
        (provider_field(provider, "min_inclusive", "min"),
         provider_field(provider, "max_inclusive", "max"))
        if kind == "minecraft:trapezoid"
        else (provider.get("min_inclusive"), provider.get("max_inclusive"))
    )
    low, high = native_i32(low, "processor provider minimum"), native_i32(high, "processor provider maximum")
    if low > high:
        raise ValueError("inverted processor provider range")
    if kind in {"minecraft:uniform", "minecraft:biased_to_bottom", "minecraft:very_biased_to_bottom",
                "minecraft:trapezoid"} and high - low + 1 > MAX_NATIVE_I32:
        raise ValueError("processor provider inclusive draw exceeds signed 32-bit range")
    if kind == "minecraft:very_biased_to_bottom":
        # The current native sampler ignores the stored inner parameter
        # and always uses the default number of nested draws.
        if native_i32(provider.get("inner", 1), "processor provider inner") != 1:
            raise ValueError("review unsupported processor provider inner")
    elif kind == "minecraft:trapezoid":
        plateau = native_i32(provider.get("plateau"), "processor provider plateau")
        if plateau < 0 or (plateau == 0 and low == -MAX_NATIVE_I32 - 1):
            raise ValueError("invalid processor provider plateau")
    elif kind == "minecraft:clamped":
        processor_int_provider(provider.get("source"), depth + 1)
    elif kind == "minecraft:clamped_normal":
        # Numeric parameters must be representable by native f32.
        mean, deviation = provider.get("mean"), provider.get("deviation")
        f32_max = 3.4028234663852886e38
        if (type(mean) not in (int, float) or not -f32_max <= mean <= f32_max
                or type(deviation) not in (int, float) or not 0 <= deviation <= f32_max):
            raise ValueError("invalid clamped normal processor provider parameters")


def processor_tag(value):
    key(value.removeprefix("#") if isinstance(value, str) else value)


def processor_scalar_fields(kind, processor):
    if kind == "minecraft:block_rot":
        rule_probability(processor.get("integrity"), "processor integrity")
        blocks = processor.get("rottable_blocks")
        if blocks is not None:
            if isinstance(blocks, str):
                processor_tag(blocks)
            else:
                for block in entries(blocks):
                    key(block)
    elif kind == "minecraft:block_age":
        rule_probability(processor.get("mossiness"), "processor mossiness")
    elif kind == "minecraft:block_ignore":
        for state in entries(processor.get("blocks")):
            rule_state(state)
    elif kind == "minecraft:gravity":
        heightmap = processor.get("heightmap", "WORLD_SURFACE_WG")
        if heightmap not in ("WORLD_SURFACE_WG", "WORLD_SURFACE", "OCEAN_FLOOR_WG", "OCEAN_FLOOR",
                             "MOTION_BLOCKING", "MOTION_BLOCKING_NO_LEAVES"):
            # The native converter silently substitutes WORLD_SURFACE_WG.
            raise ValueError("unsupported processor heightmap")
        offset = native_i32(processor.get("offset", 0), "processor gravity offset")
        if not -MAX_STRUCTURE_GRAVITY_OFFSET <= offset <= MAX_STRUCTURE_GRAVITY_OFFSET:
            raise ValueError("review processor gravity offset outside bounded vertical reach")
    elif kind == "minecraft:protected_blocks":
        processor_tag(processor.get("value"))
    elif kind == "moddedmc:position_loot_seed":
        key(processor.get("block"))
    elif kind == "minecraft:capped":
        processor_int_provider(provider_field(processor, "limit", "value"))


def processors(value):
    # A named processor-list resource is a definition, not another reference.
    if isinstance(value, str):
        raise ValueError("processor-list definition must be an object or array")
    if isinstance(value, dict):
        value = obj(value).get("processors")
    for processor in entries(value):
        capped_count = 0
        while True:
            kind = key(obj(processor).get("processor_type"))
            if kind == "moddedmc:position_loot_seed":
                processor_scalar_fields(kind, processor)
                break
            if not kind.startswith("minecraft:") or kind[10:] not in PROCESSORS:
                raise ValueError(f"custom processor {kind}")
            if kind == "minecraft:capped":
                capped_count += 1
                if capped_count > MAX_CAPPED_CHAIN:
                    raise ValueError("review capped processor delegate nesting limit")
            processor_scalar_fields(kind, processor)
            if kind == "minecraft:rule":
                for rule in entries(processor.get("rules")):
                    yield from processor_rule(rule)
            if kind != "minecraft:capped":
                break
            processor = processor.get("delegate")
            delegate_kind = key(obj(processor).get("processor_type"))
            # Engine #612 preserves nested cap slots when an exhausted cap
            # skips its delegate. The adopted native path supports bounded
            # nested cap chains; validate each provider and terminal processor.
            # Gravity still executes only in the top-level template loop.
            if delegate_kind == "minecraft:gravity":
                raise ValueError(f"review unsupported capped delegate {delegate_kind}")


def pool_processors(value):
    """Raw pool elements support a named list or only an empty inline object."""
    if isinstance(value, str):
        yield PROCESSOR, value
    elif isinstance(value, dict):
        row = obj(value)
        if set(row) != {"processors"}:
            raise ValueError("invalid inline pool processor reference")
        if entries(row["processors"]):
            # RawPoolElement::single currently discards nonempty inline lists
            # (debug-asserting they are empty). Do not stage lost behavior.
            raise ValueError("nonempty inline pool processors require a named processor list")
    else:
        raise ValueError("invalid pool processor reference")
