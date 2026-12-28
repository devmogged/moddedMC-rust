"""Finite render channels for reviewed original rigs; no Java expressions are evaluated."""


def lobster_cycles(parts):
    # Pinned 1.22.9 ModelLobster.setupAnim used Citadel 2.6.0 with movementScale=1.
    # Signed biases invert with the whole rotation; the body uses Citadel's negative bounce.
    rows = (
        ("antenna_left", "pitch", "entity", 0.15, 0.3, 0, 0, False),
        ("antenna_right", "pitch", "entity", 0.15, 0.3, 0, 0, True),
        ("tail", "pitch", "entity", 0.1, 0.06, 1, -0.1, False),
        ("tail2", "pitch", "entity", 0.1, 0.045, 1, 0.1, False),
        ("legs_left", "pitch", "stride", 3, 0.48, 0, 0, False),
        ("legs_left", "yaw", "stride", 3, 0.6, 1, 0.1, False),
        ("legs_right", "pitch", "stride", 3, 0.48, 0, 0, False),
        ("legs_right", "yaw", "stride", 3, 0.6, 1, 0.1, True),
        ("body", "bounce_y", "stride", 1.5, 2.4, 0, 0, False),
        ("arm_left", "yaw", "stride", 3, 0.6, 2, 0, True),
        ("arm_right", "yaw", "stride", 3, 0.6, 2, 0, True),
    )
    names = {part["name"] for part in parts}
    if not {part for part, *_ in rows} <= names:
        raise ValueError("reviewed Lobster motion references an absent bone")
    fields = ("part", "axis", "clock", "frequency", "amplitude", "phase", "bias", "inverted")
    return [dict(zip(fields, row, strict=True)) for row in rows]


def mantis_shrimp_cycles(parts):
    """Unconditional ModelMantisShrimp.setupAnim channels from 1.22.9."""
    rows = (
        ("whisker_left", "pitch", "entity", .15, .3, 0, -.25, False),
        ("whisker_right", "pitch", "entity", .15, .3, 0, .25, True),
        ("whisker_left", "yaw", "entity", .1, .225, 1, 0, False),
        ("whisker_right", "yaw", "entity", .1, .225, 1, 0, False),
        ("flapper_left", "yaw", "entity", .1, .225, 2, -.3, False),
        ("flapper_right", "yaw", "entity", .1, .225, 2, -.3, True),
        ("arm_left", "yaw", "entity", .1, .15, 1, -.2, False),
        ("arm_right", "yaw", "entity", .1, .15, 1, -.2, True),
        ("legs_front", "pitch", "stride", .9, .6, 2, 0, True),
        ("legs_front", "bounce_y", "stride", .45, 2.4, 0, 0, False),
        ("legs_back", "pitch", "stride", .9, .12, 2, 0, True),
        ("legs_back", "bounce_y", "stride", .45, 2.4, 0, 0, False),
    )
    names = {part["name"] for part in parts}
    required = {part for part, *_ in rows} | {
        "eye_left", "eye_right", "fist_left", "fist_right",
        "root", "body", "head", "tail",
    }
    if not required <= names:
        raise ValueError("reviewed Mantis Shrimp joints missing")
    fields = ("part", "axis", "clock", "frequency", "amplitude", "phase", "bias", "inverted")
    return [dict(zip(fields, row, strict=True)) for row in rows]
