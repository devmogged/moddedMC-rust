"""Review registry maps only when the native port declares the value fields it reads."""

import re

FILE = "data-map-rules.json"
ID = re.compile(r"#?[a-z0-9_.-]+:[a-z0-9_.-]+(?:/[a-z0-9_.-]+)*")


def reviewed(port):
    from port_jar import canonical, decode, safe_path

    if not port or not (path := port / FILE).is_file():
        return {}
    rules = decode(safe_path(path).read_bytes(), FILE)[0]
    if not isinstance(rules, dict) or not rules:
        raise ValueError(f"{FILE}: expected map paths with reviewed value schemas")
    for path, schema in rules.items():
        parts = canonical(path).split("/")
        if len(parts) < 4 or parts[1] != "data_maps" or not path.endswith(".json"):
            raise ValueError(f"{FILE}: invalid map path {path}")
        validate(schema)
    return rules


def validate(schema):
    if isinstance(schema, dict) and schema:
        for key, field in schema.items():
            if not re.fullmatch("[a-z0-9_]+", key):
                raise ValueError(f"{FILE}: invalid map field {key}")
            validate(field)
    elif schema not in ("nonnegative_int", "positive_int", "nonnegative_float", "positive_float"):
        raise ValueError(f"{FILE}: unknown map value schema {schema!r}")


def matches(schema, value):
    if isinstance(schema, dict):
        return (isinstance(value, dict) and value.keys() <= schema.keys()
                and all(matches(schema[key], raw) for key, raw in value.items()))
    if schema.endswith("_int"):
        valid = type(value) is int and 0 <= value <= 2**31 - 1
    else:
        valid = type(value) in (int, float) and 0 <= value <= float.fromhex("0x1.fffffep127")
    # Positive Java floats must remain positive after rounding to binary32.
    return valid and (schema.startswith("nonnegative") or value > 2**-150)


def reason(value, schema):
    if schema is None:
        return "review data_maps"
    if (not isinstance(value, dict) or value.keys() - {"replace", "remove", "values"}
            or type(value.get("replace", False)) is not bool
            or not isinstance(value.get("remove", []), list)
            or not isinstance(value.get("values", {}), dict)):
        return "review data map structure"
    for key in [*value.get("values", {}), *value.get("remove", [])]:
        if not isinstance(key, str) or not ID.fullmatch(key):
            return "review data map key"
    for key, raw in value.get("values", {}).items():
        if not matches(schema, raw):
            return f"review data map value for {key}"
    return None
