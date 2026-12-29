"""Run trusted client fixtures in isolated worlds against one pinned selection of native packages."""

import concurrent.futures
import hashlib
import json
import math
import os
import re
import threading
import subprocess
import sys
import tempfile
import time
import zipfile
from collections import Counter
from fnmatch import fnmatchcase
from pathlib import Path

import port_actions
import port_art
import port_audit
import port_capacity
import port_checks
import port_jar
import port_probe
import port_prune
import port_screen_art
import port_server
import port_trial
from fast_scenario import item_replace_feedback_issue, uuid_cardinality_feedback_issue

SHARED = {"minecraft", "moddedmc", "c", "forge", "neoforge"}
SETUP = re.compile(
    r"^cmd\s+(?:setblock(?:\s+\S+){3}|fill(?:\s+\S+){6}|give\s+\S+|summon|"
    r"item\s+replace\s+(?:entity\s+\S+|block(?:\s+\S+){3})\s+\S+\s+with)"
    r"\s+([a-z0-9_.-]+):([a-z0-9_./-]+)(?=[\s\[{]|$)")

_INT32_MAX = 2147483647
_INT32_MIN = -2147483648
_PUMPKIN_COORD = re.compile(r"^-?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)$")
_ACTION_NAME = re.compile(r"^[a-z_]+$")
_SCREENSHOT_NAME = re.compile(r"^[A-Za-z0-9_-]{1,80}$")
_UUID_RE = re.compile(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")
_DISALLOWED_CLIENT_STEP = frozenset({"join", "reconnect", "teleport", "camera", "assert_result"})
_SLOT_CLICK_MODES = frozenset({"pickup", "quick_move", "swap", "throw"})
_INPUT_COMMANDS = frozenset({"move", "jump", "sneak", "use", "attack", "key_press"})
_MOVE_KEY_MAP = {
    "forward": "key.forward",
    "back": "key.back",
    "left": "key.left",
    "right": "key.right",
}
_BUILTIN_KEY_MAP = {
    "jump": "key.jump",
    "sneak": "key.sneak",
    "use": "key.use",
    "attack": "key.attack",
}
_INPUT_PHASES = frozenset({"tap", "hold", "release"})
_OPEN_SCREENS = frozenset({"inventory", "chat", "pause", "advancements"})
_SCREEN_KEYS = frozenset({"tab", "enter", "escape", "select_all"})
_TAG_REGISTRIES = frozenset({"item", "block"})
_INTERACTION_HANDS = frozenset({"main", "off"})
_BLOCK_POS_COMMANDS = frozenset({"assert_model", "assert_block_part", "assert_display_mesh", "assert_render_state_changes"})
_MOVING_AUDIO_PHASES = frozenset({"arm", "playing", "expired", "stopped"})
_ARG_CHECKED_ACTIONS = frozenset({
    "assert_result", "wait_position", "camera", "teleport", "look_at",
    "slot_click", "slot_drag", "hotbar_select", "wait_ticks", "screenshot",
    "move", "jump", "sneak", "use", "attack", "key_press", "bind_key",
    "open_screen", "screen_key", "screen_click", "type_text", "scroll",
    "arm_landing", "landing_trace", "assert_landing",
    "read_tag", "assert_chat", "assert_hud_text", "frame_stats", "log_tail",
    "predict_interaction", "set_hud_hidden", "set_subtitles", "set_control_key",
    "moving_audio", "assert_model", "assert_block_part", "assert_display_mesh",
    "assert_render_state_changes",
})
_MAX_CLIENT_ISSUES = 8
_MAX_CLIENT_REPORT_CHARS = 760


def uncomment_step(raw):
    """Strip inline scenario comments matching engine/harness/src/scenario.rs."""
    step = raw.strip()
    if not step:
        return ""
    if step[0] == "#" and (len(step) == 1 or step[1].isspace()):
        return ""
    if "#" not in step:
        return step
    quote = None
    escaped = False
    whitespace = True
    end = len(step)
    for index, ch in enumerate(step):
        if escaped:
            escaped = False
        elif ch == "\\":
            escaped = True
        elif quote == ch:
            quote = None
        elif quote is None:
            if ch == "#" and whitespace and (index + 1 == end or step[index + 1].isspace()):
                return step[:index].rstrip()
            if ch in ("'", '"'):
                quote = ch
        whitespace = ch.isspace()
    return step


def _is_num(value):
    kind = type(value)
    if kind is float:
        return math.isfinite(value)
    if kind is int:
        bits = value.bit_length()
        if bits <= 1023:
            return True
        if bits > 1024:
            return False
        try:
            return math.isfinite(float(value))
        except OverflowError:
            return False
    return False


def _is_int(value, minimum=0, maximum=_INT32_MAX):
    kind = type(value)
    if kind is int:
        return minimum <= value <= maximum
    if kind is float:
        return math.isfinite(value) and minimum <= value <= maximum and value.is_integer()
    return False


def _in_enum(value, allowed):
    return isinstance(value, str) and value in allowed


def _is_step_ticks(token):
    if not (token.isascii() and token.isdigit()):
        return False
    if len(token) <= 5:
        return 1 <= int(token) <= 10000
    trimmed = token.lstrip("0")
    return bool(trimmed) and len(trimmed) <= 5 and int(trimmed) <= 10000


def _safe_json_int(token):
    if len(token) > 320:
        return float("-inf") if token[0] == "-" else float("inf")
    return int(token)


def _parse_client_payload(payload, number, add, *, loads=json.loads):
    """Parse a client action JSON object and validate harness-reserved token/timeout_ms."""
    if not payload:
        return {}
    try:
        args = loads(payload)
    except json.JSONDecodeError:
        return None
    except ValueError:
        try:
            args = loads(payload, parse_int=_safe_json_int)
        except ValueError:
            return None
    if not isinstance(args, dict):
        return None
    if "token" in args:
        add(number, "client authentication is managed by the harness")
    if "timeout_ms" in args and not _is_int(args["timeout_ms"], 1, 300000):
        add(number, "timeout_ms must be an integer in 1..300000")
    return args


def _is_pos3(value, *, integer=False):
    if not isinstance(value, list) or len(value) != 3:
        return False
    if integer:
        return all(_is_int(item, _INT32_MIN, _INT32_MAX) for item in value)
    return all(_is_num(item) for item in value)


def _format_decimal_coord(token):
    return "0.0" if token == "-0" else f"{token}.0"


def _format_scalar(value):
    return f"{round(value, 4):g}"


def _parse_tp_testclient(step, line_number):
    """Parse a direct `cmd tp/teleport TestClient X Y Z ...` that centers bare integer X/Z."""
    rest = step[3:].lstrip()
    if rest.startswith("/"):
        rest = rest[1:]
    parts = rest.split()
    if len(parts) < 5:
        return None
    verb = parts[0]
    if verb.startswith("minecraft:"):
        verb = verb[10:]
    if verb not in ("tp", "teleport") or parts[1].lower() != "testclient":
        return None
    tx, ty, tz = parts[2], parts[3], parts[4]
    if not (_PUMPKIN_COORD.fullmatch(tx) and _PUMPKIN_COORD.fullmatch(ty) and _PUMPKIN_COORD.fullmatch(tz)):
        return None
    x_bare = "." not in tx
    z_bare = "." not in tz
    if not (x_bare or z_bare):
        return None
    vx, vy, vz = float(tx), float(ty), float(tz)
    if not (math.isfinite(vx) and math.isfinite(vy) and math.isfinite(vz)):
        return None
    # Pinned engine teleport uses Vec3ArgumentType::Default: bare absolute integer
    # X and Z add +0.5, while Y and explicit decimals are not centered.
    return (
        line_number, tx, tz,
        (vx, vy, vz),
        (vx + (0.5 if x_bare else 0.0), vy, vz + (0.5 if z_bare else 0.0)),
        x_bare, z_bare,
    )


def _format_tp_wait_contradiction(tp_info, tol, actual_dist):
    _, tx, tz, _, actual_pos, x_bare, z_bare = tp_info
    centered = []
    fixes = []
    if x_bare:
        centered.append(f"X={tx}->{_format_scalar(actual_pos[0])}")
        fixes.append(f"X={_format_decimal_coord(tx)}")
    if z_bare:
        centered.append(f"Z={tz}->{_format_scalar(actual_pos[2])}")
        fixes.append(f"Z={_format_decimal_coord(tz)}")
    detail = f"cmd tp centers bare {', '.join(centered)} (dist {_format_scalar(actual_dist)} > tol {_format_scalar(tol)})"
    return f"{detail}; use {', '.join(fixes)} in cmd tp (or client teleport/camera)"


def _check_look_args(args, action, number, add):
    if "pos" in args:
        if not _is_pos3(args["pos"]):
            add(number, f"{action} pos needs 3 finite numbers")
    else:
        yaw, pitch = args.get("yaw"), args.get("pitch")
        if not _is_num(yaw):
            add(number, f"{action} needs finite yaw")
        if not _is_num(pitch) or not -90 <= pitch <= 90:
            add(number, f"{action} needs finite pitch in -90..90")


def client_action_issues(lines):
    """Collect deterministic runner, teleport-centering and Testkit refusals in one pass."""
    issues = []
    connected = False
    joined = False
    has_last = False
    armed_landing = False
    held_keys = set()
    screenshots = set()
    pending_tp = None
    pending_command = None
    loads = json.loads
    arg_checked = _ARG_CHECKED_ACTIONS
    disallowed_step = _DISALLOWED_CLIENT_STEP
    action_match = _ACTION_NAME.fullmatch
    shot_match = _SCREENSHOT_NAME.fullmatch
    uuid_match = _UUID_RE.fullmatch
    input_cmds = _INPUT_COMMANDS
    block_pos_cmds = _BLOCK_POS_COMMANDS

    def add(ref, message):
        issues.append((str(ref), message))

    for number, raw in enumerate(lines, 1):
        step = raw.strip()
        if not step:
            continue
        c0 = step[0]
        if c0 == "#" and (len(step) == 1 or step[1].isspace()):
            continue
        if "#" in step:
            step = uncomment_step(step)
            if not step:
                continue
            c0 = step[0]
        if pending_command is not None:
            previous, command = pending_command
            parts = step.split(None, 1)
            if len(parts) == 2 and parts[0] == "expect":
                if issue := (item_replace_feedback_issue(command, parts[1])
                             or uuid_cardinality_feedback_issue(command, parts[1])):
                    add(f"{previous}->{number}", issue)
            pending_command = None
        if c0 == "r":
            pending_tp = None
            if step == "restart" and connected:
                add(number, "client disconnect required before restart")
            continue
        if c0 != "c":
            pending_tp = None
            continue
        if step.startswith(("cmd ", "cmd\t")):
            pending_command = (number, step.split(None, 1)[1])
            pending_tp = _parse_tp_testclient(step, number) if ("tp" in step or "teleport" in step) else None
            continue
        if step.startswith(("client ", "client\t")):
            parts = step.split(None, 2)
            if len(parts) < 2 or not action_match(parts[1]):
                pending_tp = None
                continue
            action = parts[1]
            payload = parts[2] if len(parts) == 3 else ""
            step_ticks = None
        elif step.startswith(("client-step ", "client-step\t")):
            parts = step.split(None, 3)
            if len(parts) < 3 or not action_match(parts[2]):
                pending_tp = None
                continue
            step_ticks = parts[1]
            action = parts[2]
            payload = parts[3] if len(parts) == 4 else ""
        else:
            pending_tp = None
            continue

        prev_tp = pending_tp
        pending_tp = None

        if step_ticks is not None:
            if not _is_step_ticks(step_ticks):
                add(number, "client-step requires 1..10000 server ticks")
            if action in disallowed_step:
                add(number, f"client-step cannot be used with {action}")

        if action == "join":
            if connected:
                add(number, "client disconnect required before join")
            if payload:
                args = _parse_client_payload(payload, number, add, loads=loads)
                if args and any(k not in ("timeout_ms", "token") for k in args):
                    add(number, "join accepts only timeout_ms")
            connected = True
            joined = True
            has_last = True
            continue
        if action == "reconnect":
            if not joined:
                add(number, "client join required before reconnect")
            if payload and ("token" in payload or "timeout_ms" in payload or "\\u" in payload):
                _parse_client_payload(payload, number, add, loads=loads)
            connected = True
            held_keys.clear()
            armed_landing = False
            has_last = True
            continue
        if action == "disconnect":
            if payload and ("token" in payload or "timeout_ms" in payload or "\\u" in payload):
                _parse_client_payload(payload, number, add, loads=loads)
            connected = False
            held_keys.clear()
            armed_landing = False
            has_last = True
            continue

        if action not in arg_checked:
            has_last = True
            if payload and ("token" in payload or "timeout_ms" in payload or "\\u" in payload):
                _parse_client_payload(payload, number, add, loads=loads)
            continue

        args = _parse_client_payload(payload, number, add, loads=loads)
        if args is None:
            if action != "assert_result":
                has_last = True
            continue  # The harness reports JSON syntax errors.

        if action == "assert_result":
            if not has_last:
                add(number, "assert_result requires an earlier client action")
            pointer = args.get("pointer")
            if not isinstance(pointer, str) or (pointer and not pointer.startswith("/")):
                add(number, "assert_result pointer must be '' or start with '/'")
            if "equals" not in args:
                add(number, "assert_result requires equals")
            continue

        has_last = True

        if action == "wait_position":
            pos = args.get("pos")
            pos_ok = _is_pos3(pos)
            if not pos_ok:
                add(number, "wait_position pos needs 3 finite numbers")
            tol = args.get("tolerance", 0.1)
            tol_ok = _is_num(tol) and tol >= 0
            if not tol_ok:
                add(number, "wait_position tolerance must be a finite number >= 0")
            if prev_tp is not None and step_ticks is None and pos_ok and tol_ok:
                raw_dist = math.dist(prev_tp[3], pos)
                actual_dist = math.dist(prev_tp[4], pos)
                if raw_dist <= tol and actual_dist > tol:
                    add(f"{prev_tp[0]}->{number}",
                        _format_tp_wait_contradiction(prev_tp, tol, actual_dist))
        elif action == "camera":
            if not _is_pos3(args.get("pos")):
                add(number, "camera pos needs 3 finite numbers")
            if not _is_num(args.get("yaw")):
                add(number, "camera needs finite yaw")
            pitch = args.get("pitch")
            if not _is_num(pitch) or not -90 <= pitch <= 90:
                add(number, "camera needs finite pitch in -90..90")
            if "tolerance" in args:
                tol = args["tolerance"]
                if not _is_num(tol) or not 0 < tol <= 0.1:
                    add(number, "camera tolerance must be in (0, 0.1]")
        elif action == "teleport":
            if not _is_pos3(args.get("pos")):
                add(number, "teleport pos needs 3 finite numbers")
            if "tolerance" in args:
                tol = args["tolerance"]
                if not _is_num(tol) or tol < 0:
                    add(number, "teleport tolerance must be a finite number >= 0")
        elif action == "look_at":
            _check_look_args(args, "look_at", number, add)
        elif action == "slot_click":
            # Testkit.slotClick reads button through Wire.integer even for SWAP.
            for field, maximum in (("slot", _INT32_MAX), ("button", 1)):
                if not _is_int(args.get(field), 0, maximum):
                    add(number, f"slot_click needs integer {field} in 0..{maximum}")
            if not _in_enum(args.get("mode", "pickup"), _SLOT_CLICK_MODES):
                add(number, "unsupported slot_click mode")
        elif action == "slot_drag":
            if not _is_int(args.get("button"), 0, 1):
                add(number, "slot_drag needs integer button in 0..1")
            slots = args.get("slots")
            if not isinstance(slots, list) or not 1 <= len(slots) <= 1024:
                add(number, "slot_drag needs 1..1024 slot indices")
            else:
                seen = set()
                for entry in slots:
                    if not _is_int(entry, 0, _INT32_MAX):
                        add(number, f"slot_drag needs integer slot in 0..{_INT32_MAX}")
                        break
                    slot_id = int(entry)
                    if slot_id in seen:
                        add(number, f"slot_drag has duplicate slot {slot_id}")
                        break
                    seen.add(slot_id)
        elif action == "hotbar_select":
            if not _is_int(args.get("slot"), 0, 8):
                add(number, "hotbar_select needs integer slot in 0..8")
        elif action == "wait_ticks":
            if not _is_int(args.get("ticks"), 0, 100000):
                add(number, "wait_ticks needs integer ticks in 0..100000")
        elif action == "screenshot":
            shot_name = args.get("name")
            if not isinstance(shot_name, str) or not shot_match(shot_name):
                add(number, "screenshot needs name matching [A-Za-z0-9_-]{1,80}")
            elif shot_name in screenshots:
                add(number, f"duplicate screenshot name {shot_name!r}")
            else:
                screenshots.add(shot_name)
            if "pos" in args or "yaw" in args:
                _check_look_args(args, "screenshot", number, add)
            for flag in ("hide_hud", "show_hitboxes", "wait_chunks"):
                if flag in args and type(args[flag]) is not bool:
                    add(number, f"screenshot {flag} must be boolean")
        elif action in input_cmds:
            if action == "move":
                direction = args.get("direction")
                if not _in_enum(direction, _MOVE_KEY_MAP):
                    add(number, "move direction must be forward, back, left or right")
                    key = None
                else:
                    key = _MOVE_KEY_MAP[direction]
            elif action == "key_press":
                mapping = args.get("mapping")
                if not isinstance(mapping, str) or not mapping:
                    add(number, "key_press needs string mapping")
                    key = None
                else:
                    key = mapping
            else:
                key = _BUILTIN_KEY_MAP[action]
            if "ticks" in args and not _is_int(args["ticks"], 1, 100000):
                add(number, f"{action} ticks must be an integer in 1..100000")
            phase = args.get("phase", "tap")
            phase_ok = _in_enum(phase, _INPUT_PHASES)
            if not phase_ok:
                add(number, f"{action} phase must be tap, hold or release")
            sneaking = args.get("sneaking", False)
            if type(sneaking) is not bool:
                add(number, f"{action} sneaking must be boolean")
                sneaking = False
            elif sneaking and (phase != "tap" or action not in ("use", "attack")):
                add(number, f"{action} sneaking requires use or attack with phase tap")
            if key is not None and phase_ok:
                if phase == "hold":
                    if key in held_keys:
                        add(number, f"{action} mapping already held")
                    else:
                        held_keys.add(key)
                elif phase == "tap":
                    if key in held_keys:
                        add(number, f"{action} mapping already held")
                    elif sneaking and action in ("use", "attack") and "key.sneak" in held_keys:
                        add(number, f"{action} sneaking requires sneak mapping not already held")
                else:
                    if key not in held_keys:
                        add(number, f"{action} mapping not held")
                    else:
                        held_keys.discard(key)
        elif action == "bind_key":
            if held_keys:
                add(number, "release held mappings before bind_key")
            if not isinstance(args.get("mapping"), str) or not isinstance(args.get("key"), str):
                add(number, "bind_key needs string mapping and key")
        elif action == "open_screen":
            if not _in_enum(args.get("screen"), _OPEN_SCREENS):
                add(number, "open_screen needs inventory, chat, pause or advancements")
        elif action == "screen_key":
            key_name = args.get("key")
            if not isinstance(key_name, str) or (
                    key_name not in _SCREEN_KEYS and not key_name.startswith("key.keyboard.")):
                add(number, "unsupported screen_key key")
            if "slot" in args and not _is_int(args["slot"], 0, _INT32_MAX):
                add(number, f"screen_key slot must be an integer in 0..{_INT32_MAX}")
        elif action == "screen_click":
            if "slot" in args:
                if any(other in args for other in ("dx", "dy", "label")):
                    add(number, "screen_click slot cannot be combined with dx, dy or label")
                if not _is_int(args["slot"], 0, _INT32_MAX):
                    add(number, f"screen_click slot must be an integer in 0..{_INT32_MAX}")
            if "button" in args and not _is_int(args["button"], 0, 1):
                add(number, "screen_click button must be an integer in 0..1")
            if "drag_to" in args:
                drag_to = args["drag_to"]
                if not (isinstance(drag_to, list) and len(drag_to) == 2 and all(_is_num(v) for v in drag_to)):
                    add(number, "screen_click drag_to needs [dx, dy] finite numbers")
            for flag in ("shift", "control"):
                if flag in args and type(args[flag]) is not bool:
                    add(number, f"screen_click {flag} must be boolean")
        elif action == "type_text":
            text = args.get("text")
            if (not isinstance(text, str) or not 1 <= len(text) <= 128
                    or any(ord(ch) < 32 or 127 <= ord(ch) <= 159 for ch in text)):
                add(number, "type_text needs 1..128 non-control characters")
        elif action == "scroll":
            if not _is_num(args.get("amount")):
                add(number, "scroll needs finite amount")
            if "repeat" in args and not _is_int(args["repeat"], 1, 16):
                add(number, "scroll repeat must be an integer in 1..16")
            if "screen_offset" in args:
                offset = args["screen_offset"]
                if "slot" in args or not (isinstance(offset, list) and len(offset) == 2 and all(_is_num(v) for v in offset)):
                    add(number, "scroll screen_offset needs [x, y] finite numbers without slot")
            elif "slot" in args and not _is_int(args["slot"], 0, _INT32_MAX):
                add(number, f"scroll slot must be an integer in 0..{_INT32_MAX}")
        elif action == "arm_landing":
            if not _is_pos3(args.get("pos")) or type(args.get("crouching")) is not bool:
                add(number, "arm_landing needs pos [x,y,z] and boolean crouching")
            armed_landing = True
        elif action == "landing_trace":
            if not armed_landing:
                add(number, "landing_trace requires arm_landing first")
        elif action == "assert_landing":
            if not armed_landing:
                add(number, "assert_landing requires arm_landing first")
            min_rise, max_rise = args.get("min_rise"), args.get("max_rise")
            if not (_is_num(min_rise) and _is_num(max_rise) and 0 <= min_rise <= max_rise <= 16):
                add(number, "assert_landing needs 0 <= min_rise <= max_rise <= 16")
            armed_landing = False
        elif action in block_pos_cmds:
            if payload:
                if not _is_pos3(args.get("pos"), integer=True):
                    add(number, f"{action} pos needs 3 integer block coordinates")
                if action == "assert_render_state_changes":
                    if args.get("property") != "rotation":
                        add(number, "assert_render_state_changes only supports property 'rotation'")
                    if not _is_int(args.get("ticks"), 1, 100000):
                        add(number, "assert_render_state_changes needs integer ticks in 1..100000")
        elif action == "read_tag":
            if not _in_enum(args.get("registry"), _TAG_REGISTRIES) or not isinstance(args.get("tag"), str):
                add(number, "read_tag needs registry item/block and string tag")
        elif action == "assert_chat":
            text = args.get("text")
            if not isinstance(text, str) or not text.strip():
                add(number, "assert_chat needs non-blank text")
        elif action == "assert_hud_text":
            pattern = args.get("pattern")
            if not isinstance(pattern, str) or len(pattern) > 160:
                add(number, "assert_hud_text needs string pattern of at most 160 chars")
            if "present" in args and type(args["present"]) is not bool:
                add(number, "assert_hud_text present must be boolean")
        elif action == "frame_stats":
            if not _is_int(args.get("frames"), 1, 100000):
                add(number, "frame_stats needs integer frames in 1..100000")
        elif action == "log_tail":
            if "lines" in args and not _is_int(args["lines"], 1, 1000):
                add(number, "log_tail lines must be an integer in 1..1000")
        elif action == "predict_interaction":
            if not _in_enum(args.get("hand"), _INTERACTION_HANDS):
                add(number, "predict_interaction hand must be main or off")
        elif action == "set_hud_hidden":
            if type(args.get("hidden")) is not bool:
                add(number, "set_hud_hidden needs boolean hidden")
        elif action == "set_subtitles":
            if "enabled" in args and type(args["enabled"]) is not bool:
                add(number, "set_subtitles enabled must be boolean")
        elif action == "set_control_key":
            if "down" in args and type(args["down"]) is not bool:
                add(number, "set_control_key down must be boolean")
        elif action == "moving_audio":
            phase = args.get("phase")
            if not _in_enum(phase, _MOVING_AUDIO_PHASES):
                add(number, "moving_audio phase must be arm, playing, expired or stopped")
            elif phase == "arm":
                entity = args.get("entity")
                if not isinstance(args.get("id"), str) or not isinstance(entity, str) or not uuid_match(entity):
                    add(number, "moving_audio arm needs string id and UUID entity")
            else:
                if not _is_int(args.get("updates"), 0, _INT32_MAX) or not _is_int(args.get("lease"), 1, _INT32_MAX):
                    add(number, "moving_audio needs integer updates >= 0 and lease >= 1")
                if phase == "playing" and not (
                        _is_num(args.get("gain")) and _is_num(args.get("pitch")) and _is_pos3(args.get("pos"))):
                    add(number, "moving_audio playing needs finite gain, pitch and pos")
    return issues


def format_client_action_issues(issues, name, *, max_issues=_MAX_CLIENT_ISSUES, max_chars=_MAX_CLIENT_REPORT_CHARS):
    """Format one or more preflight findings into a single bounded diagnostic string."""
    if len(issues) == 1:
        ref, message = issues[0]
        text = f"{name}:{ref}: {message}"
        return text if len(text) <= max_chars else text[:max_chars - 3] + "..."
    header = f"{name}: {len(issues)} preflight issues: "
    shown = []
    used = len(header)
    for index, (ref, message) in enumerate(issues):
        if len(shown) == max_issues:
            break
        label = f"lines {ref}" if "->" in ref else f"line {ref}"
        item = f"{label}: {message.replace(' in cmd tp (or client teleport/camera)', '')}"
        sep = "; " if shown else ""
        remaining = len(issues) - index - 1
        reserve = len(f" (+{remaining} more)") if remaining else 0
        if shown and used + len(sep) + len(item) + reserve > max_chars:
            break
        shown.append(item)
        used += len(sep) + len(item)
    omitted = len(issues) - len(shown)
    suffix = f" (+{omitted} more)" if omitted else ""
    text = header + "; ".join(shown) + suffix
    return text if len(text) <= max_chars else text[:max_chars - 3] + "..."


def check_client_actions(lines, name):
    """Catch deterministic runner, teleport-centering and Testkit refusals before boot."""
    issues = client_action_issues(lines)
    if issues:
        raise ValueError(format_client_action_issues(issues, name))


def setup_resources(lines):
    """Find direct commands that depend on another package before starting the client."""
    needed = {}
    for number, line in enumerate(lines, 1):
        match = SETUP.match(line.strip())
        if match and match[1] not in SHARED:
            needed.setdefault(match[1], dict(line=number, resource=f"{match[1]}:{match[2]}"))
    return needed


def setup_packages(cases, selected=(), directory=None):
    """Yield unambiguous workspace owners of setup commands, without enabling packages."""
    wanted = {ns for row in cases for ns in row["setup"]}
    if directory is not None:
        for name in selected:
            with zipfile.ZipFile(port_jar.safe_path(directory / f"{name}.mmc")) as archive:
                wanted.difference_update(port_art.namespaces(archive))
    if not wanted:
        return
    owners = {ns: set() for ns in wanted}
    for assets in (port_trial.ROOT / "mods").glob("*/resources/assets"):
        port = assets.parent.parent
        if not port_checks.valid_package(port.name) or not (port / "Cargo.toml").is_file():
            continue
        for folder in assets.iterdir():
            if folder.name in wanted and folder.is_dir():
                owners[folder.name].add(port.name)
    for row in cases:
        missing = {}
        for ns, evidence in row["setup"].items():
            if ns not in owners or len(owners[ns]) != 1:
                continue
            name, = owners[ns]
            if name not in selected and re.sub("[-_]", "", name) == re.sub("[-_]", "", ns):
                missing[name] = evidence
        if missing:
            yield row, missing


def preflight(cases, selected, directory):
    for row, missing in setup_packages(cases, selected, directory):
        reason = "; ".join(f"line {m['line']} uses {m['resource']}, add --with-package {name}"
                           for name, m in sorted(missing.items()))
        row.update(status="blocked", reason=reason, missing=missing)
    for row in cases:
        path = port_actions.TESTS / "client" / (row["scenario"] + ".txt")
        try:
            check_client_actions(port_jar.safe_path(path).read_text(encoding="utf-8-sig").splitlines(), row["scenario"])
        except (OSError, ValueError, RuntimeError) as error:
            message = str(error)[:800]
            if row["status"] == "blocked" and row.get("reason"):
                row["reason"] = f"{row['reason']}; {message}"[:800]
            else:
                row.update(status="blocked", reason=message)


def fixtures(patterns):
    """Only visit named directories. A bare * stays in tests/client."""
    if not patterns or any(not re.fullmatch(r"(?:[a-z0-9_-]+/)*[a-z0-9_*-]+", p) for p in patterns):
        raise ValueError("expected client scenario names or * patterns in a named directory")
    base = port_actions.TESTS / "client"
    for folder in sorted({p.rpartition("/")[0] for p in patterns}):
        directory = port_jar.safe_path(base / folder, directory=True)
        for path in sorted(directory.glob("*.txt")):
            name = path.relative_to(base).with_suffix("").as_posix()
            if not port_actions.CLIENT_SCENARIO.fullmatch(name):
                continue
            hits = {p for p in patterns if p.rpartition("/")[0] == folder and fnmatchcase(name, p)}
            if hits:
                yield name, path, hits


def scenes(patterns, namespaces):
    """Wildcards require an actual resource reference. Exact names also allow passive observations."""
    cases, matched = [], set()
    for name, path, hits in fixtures(patterns):
        raw = port_jar.safe_path(path).read_bytes()
        lines = raw.decode("utf-8-sig").splitlines()
        commands = "\n".join(line for line in lines if not line.lstrip().startswith("#"))
        used = namespaces.intersection(re.findall(r"(?<![\w.-])([a-z0-9_.-]+):[a-z0-9_./-]+", commands))
        if not used:
            if name not in patterns:
                continue
            hits = {name}
        if not re.search(r"(?m)^\s*client(?:-step)?\s+", commands):
            continue
        matched.update(hits)
        cases.append(dict(scenario=name, sha256=hashlib.sha256(raw).hexdigest(), namespaces=sorted(used),
                          setup=setup_resources(lines),
                          rigs=bool(re.search(r'"rig"\s*:\s*true\b', commands)), status="pending"))
        if screens := port_screen_art.required_screens(lines):
            cases[-1]["required_screens"] = screens
    if missing := set(patterns) - matched:
        raise ValueError(f"no subject client scenario matches {sorted(missing)}")
    return cases


def select(entries, args):
    releases, namespaces = [], set()
    for entry in entries:
        if "against" in entry:
            raise ValueError("use current releases for explicit client scenarios")
        port = Path(entry["port"])
        for base in ("assets", "data"):
            root = port / "resources" / base
            if root.is_dir():
                namespaces.update(p.name for p in root.iterdir() if p.is_dir() and port_jar.identifier(p.name))
        jar = Path(entry["jar"]).resolve(strict=True)
        if os.pathsep in str(jar):
            raise ValueError("release path contains an asset search-path separator")
        releases.append(dict(package=port_probe.package_name(port), jar=str(jar), sha256=port_server.digest(jar)))
    names = sorted({r["package"] for r in releases} | set(args.with_package))
    if not names or not all(map(port_checks.valid_package, names)):
        raise ValueError("expected named native packages")
    cases = scenes(args.scenario, namespaces - SHARED)
    dependencies = (port_checks.workspace_dependencies(entries, names) if args.verify_client is None
                    else port_checks.boot_dependencies(args.verify_client, names))
    return dict(kind="client", releases=releases, dependencies=dependencies, client=[], cases=cases,
                packaged_only=not args.release_art, status="listed")


def harness_report(record, stderr, code):
    """A parser or launcher error may prevent the harness from writing JSON at all."""
    try:
        return json.loads(record.read_bytes())
    except ValueError as error:
        with stderr.open("rb") as stream:
            size = stream.seek(0, os.SEEK_END)
            stream.seek(0)
            detail = stream.read(800)
            if size > 800:
                stream.seek(-400, os.SEEK_END)
                detail = detail[:400] + b" ... " + stream.read(400)
        message = detail.decode("utf-8", errors="replace").strip()
        raise ValueError(f"client harness exit {code}, invalid report: {message or error}") from error


def _trial_run(trial, directory):
    if trial is None or not isinstance(directory, str):
        return None
    run = Path(directory)
    if run.is_absolute() and run != trial and run.is_relative_to(trial) and ".." not in run.parts:
        return run


def launcher_signal(trial, directory, *, before_first_readiness=False, narrator_render_failure=False):
    """Return only a known exception/graphics category. Never copy launcher log text."""
    if not (run := _trial_run(trial, directory)):
        return None
    try:
        with port_jar.safe_path(run / "launcher.log").open("rb") as stream:
            size = stream.seek(0, os.SEEK_END)
            stream.seek(max(0, size - 256 * 1024))
            tail = stream.read(256 * 1024)
    except (OSError, ValueError, RuntimeError):
        return None
    # The terminal cause is more useful than an earlier warning from an optional integration.
    names = "|".join(port_audit.JAVA_LAUNCH_ERRORS).encode("ascii")
    errors = [(match.start(), match[1].decode("ascii")) for match in
              re.finditer(rb"(?m)^(?:Caused by: )?java\.lang\.(" + names + rb")\b", tail)]
    if before_first_readiness:
        # Observed first-boot failure under the existing forced OpenGL path.
        # A Vulkan warning alone, a generic EGL mention, or a later gameplay
        # failure is not this evidence. Retain the fixed signal, not raw logs.
        forced_egl = (
            rb"(?m)^\[(?P<t>[0-9]{2}:[0-9]{2}:[0-9]{2})\] \[Render thread/WARN\] \(Minecraft\) "
            rb"Graphics backend forced to opengl by launch argument, in-game preferred graphics backend setting is ignored\r?\n"
            rb"\[(?P=t)\] \[Render thread/ERROR\] \(Minecraft\) Failed to create backend OpenGL\r?\n"
            rb"(?:\r?\n)?com\.mojang\.renderpearl\.api\.device\.BackendCreationException: "
            rb"OpenGL is not supported: Could not load EGL library\r?$"
        )
        errors.extend((match.start(), "MissingEGL") for match in re.finditer(forced_egl, tail))
    if narrator_render_failure:
        # The actual strict render assertion names only the narrator error.
        # Require the matching bounded native-loading cause, not unrelated
        # mentions or a warning during a passing/non-render-asserted case.
        missing_flite = (
            rb"(?m)^\[[0-9]{2}:[0-9]{2}:[0-9]{2}\] \[Render thread/ERROR\] \(Minecraft\) Error while loading the narrator\r?\n"
            rb"(?:\r?\n)?com\.mojang\.text2speech\.Narrator\$InitializeException: Failed to load library flite\r?\n"
            rb"(?:[^\r\n]{0,512}\r?\n){0,24}Caused by: java\.lang\.UnsatisfiedLinkError: Unable to load library 'flite':\r?\n"
            rb"libflite\.so: cannot open shared object file: No such file or directory\r?$"
        )
        if re.search(missing_flite, tail):
            return "MissingFlite"
    return max(errors)[1] if errors else None


def _runtime_graphic_evidence(raw):
    def unique_pairs(pairs):
        result = {}
        for name, value in pairs:
            if name in result:
                raise ValueError("duplicate graphics evidence field")
            result[name] = value
        return result
    graphics = json.loads(raw, object_pairs_hook=unique_pairs)
    if not isinstance(graphics, dict):
        raise ValueError("actual graphics evidence object required")
    def version_at_least(value,minimum):
        return type(value) is list and len(value)==2 and all(type(x) is int and 0<=x<=99 for x in value) and tuple(value)>=minimum
    pixels=graphics.get("pixel_rgba")
    if (set(graphics)!={"status","egl","gl","vendor","renderer","version","pixel_rgba"}
        or graphics.get("status")!="ACTUAL_EGL_LLVMPIPE_PASS"
        or not version_at_least(graphics.get("egl"),(1,5)) or not version_at_least(graphics.get("gl"),(4,5))
        or not all(type(graphics.get(k)) is str and 0<len(graphics[k])<=1024 and graphics[k].isascii()
                   and graphics[k].isprintable() for k in ("vendor","renderer","version"))
        or "llvmpipe" not in graphics["renderer"].lower()
        or type(pixels) is not list or len(pixels)!=4
        or not all(type(a) is int and 0<=a<=255 and abs(a-b)<=2 for a,b in zip(pixels,(64,128,191,255)))):
        raise ValueError("actual authenticated software-renderer evidence mismatch")
    return graphics


def _runtime_graphic_probe(out, env, phase):
    import pathlib
    import shutil
    phase("local-graphical-executables")
    tools={n:shutil.which(n,path=env["PATH"]) for n in ("Xvfb","xauth","xvfb-run","openbox","pulseaudio","pactl")}
    missing = sorted(name for name, path in tools.items() if not path)
    if missing:
        phase("local-graphical-executables", missing_tools=missing)
        raise ValueError("required graphical/audio executables missing")
    # The old XOpenDisplay-only gate passed even when the real Stock client
    # could not load libEGL. Exercise the actual forced X11 EGL software path,
    # including a real window context, GL 4.5 core and pixel readback.
    probe=r'''"""Real software OpenGL/EGL context probe under the existing authenticated Xvfb supervisor."""
import ctypes as c
import json
import os
import pathlib
import re

def required(value, phase):
    if not value:
        raise RuntimeError("software EGL graphics preflight failed: " + phase)
    return value

display_name = os.environ.get("DISPLAY", "")
authority = pathlib.Path(os.environ["XAUTHORITY"])
required(re.fullmatch(r":\d+(?:\.\d+)?", display_name) and authority.is_file()
         and not authority.is_symlink() and authority.stat().st_mode & 63 == 0,
         "authenticated Xvfb")
required(os.environ.get("EGL_PLATFORM") == "x11" and os.environ.get("LIBGL_ALWAYS_SOFTWARE") == "1"
         and os.environ.get("GALLIUM_DRIVER") == "llvmpipe", "exact existing software renderer environment")

P, I, U, L = c.c_void_p, c.c_int, c.c_uint, c.c_ulong
x = c.CDLL("libX11.so.6")
egl = c.CDLL("libEGL.so.1")

def bind(lib, name, restype, args):
    fn = getattr(lib, name)
    fn.restype = restype
    fn.argtypes = args
    return fn

XOpenDisplay = bind(x, "XOpenDisplay", P, [c.c_char_p])
XDefaultScreen = bind(x, "XDefaultScreen", I, [P])
XDefaultVisual = bind(x, "XDefaultVisual", P, [P, I])
XVisualIDFromVisual = bind(x, "XVisualIDFromVisual", L, [P])
XRootWindow = bind(x, "XRootWindow", L, [P, I])
XCreateSimpleWindow = bind(x, "XCreateSimpleWindow", L, [P, L, I, I, U, U, U, L, L])
XMapWindow = bind(x, "XMapWindow", I, [P, L])
XSync = bind(x, "XSync", I, [P, I])
XDestroyWindow = bind(x, "XDestroyWindow", I, [P, L])
XCloseDisplay = bind(x, "XCloseDisplay", I, [P])

eglGetDisplay = bind(egl, "eglGetDisplay", P, [P])
eglInitialize = bind(egl, "eglInitialize", U, [P, c.POINTER(I), c.POINTER(I)])
eglBindAPI = bind(egl, "eglBindAPI", U, [U])
eglChooseConfig = bind(egl, "eglChooseConfig", U, [P, c.POINTER(I), c.POINTER(P), I, c.POINTER(I)])
eglGetConfigAttrib = bind(egl, "eglGetConfigAttrib", U, [P, P, I, c.POINTER(I)])
eglCreateWindowSurface = bind(egl, "eglCreateWindowSurface", P, [P, P, L, c.POINTER(I)])
eglCreateContext = bind(egl, "eglCreateContext", P, [P, P, P, c.POINTER(I)])
eglMakeCurrent = bind(egl, "eglMakeCurrent", U, [P, P, P, P])
eglGetProcAddress = bind(egl, "eglGetProcAddress", P, [c.c_char_p])
eglDestroyContext = bind(egl, "eglDestroyContext", U, [P, P])
eglDestroySurface = bind(egl, "eglDestroySurface", U, [P, P])
eglTerminate = bind(egl, "eglTerminate", U, [P])

d = None
window = 0
edpy = None
initialized = False
surface = None
ctx = None
try:
    d = required(XOpenDisplay(None), "XOpenDisplay")
    screen = XDefaultScreen(d)
    visual = XVisualIDFromVisual(required(XDefaultVisual(d, screen), "XDefaultVisual"))
    root = required(XRootWindow(d, screen), "XRootWindow")
    edpy = required(eglGetDisplay(d), "eglGetDisplay X11")
    major, minor = I(), I()
    required(eglInitialize(edpy, c.byref(major), c.byref(minor)), "eglInitialize")
    initialized = True
    required((major.value, minor.value) >= (1, 5), "EGL 1.5")
    required(eglBindAPI(0x30A2), "eglBindAPI OpenGL")
    # EGL_WINDOW_BIT, EGL_OPENGL_BIT, RGB8, depth24/stencil8.
    attrs = (I * 15)(0x3033, 0x0004, 0x3040, 0x0008,
                      0x3024, 8, 0x3023, 8, 0x3022, 8,
                      0x3025, 24, 0x3026, 8, 0x3038)
    count = I()
    required(eglChooseConfig(edpy, attrs, None, 0, c.byref(count)), "eglChooseConfig count")
    required(0 < count.value <= 1024, "bounded EGL window config count")
    configs = (P * count.value)()
    actual = I()
    required(eglChooseConfig(edpy, attrs, configs, count.value, c.byref(actual)), "eglChooseConfig")
    required(0 < actual.value <= count.value, "actual EGL window configs")
    cfg = None
    for candidate in configs[:actual.value]:
        native = I()
        required(eglGetConfigAttrib(edpy, candidate, 0x302E, c.byref(native)), "EGL_NATIVE_VISUAL_ID")
        if native.value == visual:
            cfg = candidate
            break
    required(cfg, "EGL config matching actual Xvfb visual")
    window = required(XCreateSimpleWindow(d, root, 0, 0, 64, 64, 0, 0, 0), "XCreateSimpleWindow")
    XMapWindow(d, window)
    XSync(d, 0)
    surface = required(eglCreateWindowSurface(edpy, cfg, window, (I * 1)(0x3038)), "eglCreateWindowSurface")
    # Request genuine desktop core OpenGL, not GLES or a fabricated GPU.
    context_attrs = (I * 7)(0x3098, 4, 0x30FB, 5, 0x30FD, 1, 0x3038)
    ctx = required(eglCreateContext(edpy, cfg, None, context_attrs), "eglCreateContext OpenGL core 4.5")
    required(eglMakeCurrent(edpy, surface, surface, ctx), "eglMakeCurrent")

    def proc(name, restype, *args):
        address = required(eglGetProcAddress(name.encode("ascii")), name)
        return c.CFUNCTYPE(restype, *args)(address)

    get_string = proc("glGetString", c.c_char_p, U)
    get_int = proc("glGetIntegerv", None, U, c.POINTER(I))
    gl_major, gl_minor = I(), I()
    get_int(0x821B, c.byref(gl_major))
    get_int(0x821C, c.byref(gl_minor))
    vendor = required(get_string(0x1F00), "GL_VENDOR").decode("ascii")
    renderer = required(get_string(0x1F01), "GL_RENDERER").decode("ascii")
    version = required(get_string(0x1F02), "GL_VERSION").decode("ascii")
    required("llvmpipe" in renderer.lower() and (gl_major.value, gl_minor.value) >= (4, 5),
             "actual llvmpipe core capability")
    clear_color = proc("glClearColor", None, c.c_float, c.c_float, c.c_float, c.c_float)
    clear = proc("glClear", None, U)
    finish = proc("glFinish", None)
    read_pixel = proc("glReadPixels", None, I, I, I, I, U, U, P)
    get_error = proc("glGetError", U)
    clear_color(0.25, 0.5, 0.75, 1.0)
    clear(0x00004000)
    finish()
    rgba = (c.c_ubyte * 4)()
    read_pixel(0, 0, 1, 1, 0x1908, 0x1401, c.cast(rgba, P))
    required(get_error() == 0 and all(abs(a - b) <= 2 for a, b in zip(rgba, (64, 128, 191, 255))),
             "actual software rendered/read back RGBA")
    print(json.dumps({"status": "ACTUAL_EGL_LLVMPIPE_PASS", "egl": [major.value, minor.value],
                      "gl": [gl_major.value, gl_minor.value], "vendor": vendor,
                      "renderer": renderer, "version": version, "pixel_rgba": list(rgba)},
                     sort_keys=True))
finally:
    if initialized:
        eglMakeCurrent(edpy, None, None, None)
        if ctx:
            eglDestroyContext(edpy, ctx)
        if surface:
            eglDestroySurface(edpy, surface)
        eglTerminate(edpy)
    if d:
        if window:
            XDestroyWindow(d, window)
        XCloseDisplay(d)
'''
    if hashlib.sha256(probe.encode("utf-8")).hexdigest()!="6a29212633995d06db18621f8a5c6f389819c83bd0d719858de4774849a241f6":
        raise ValueError("exact reviewed graphics probe mismatch")
    phase("authenticated-xvfb-egl-pixel")
    genv=dict(env,SDL_VIDEO_DRIVER="x11",SDL_VIDEO_FORCE_EGL="1",EGL_PLATFORM="x11",LIBGL_ALWAYS_SOFTWARE="1",GALLIUM_DRIVER="llvmpipe")
    q=subprocess.run([tools["xvfb-run"],"-a","-s","-screen 0 1280x720x24 +extension GLX -nolisten tcp",sys.executable,"-I","-B","-c",probe],env=genv,capture_output=True,timeout=35)
    if len(q.stdout) > 4096 or len(q.stderr) > 65536:
        raise ValueError("bounded actual graphics evidence streams required")
    for name, data in (("xvfb-probe.stdout", q.stdout), ("xvfb-probe.stderr", q.stderr)):
        with os.fdopen(os.open(out / name, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as file:
            file.write(data); file.flush(); os.fsync(file.fileno())
    if q.returncode or not q.stdout:
        raise ValueError("actual authenticated Xvfb EGL llvmpipe preflight failed")
    phase("typed-egl-pixel-evidence")
    graphics = _runtime_graphic_evidence(q.stdout)
    phase("private-pulse-null-sink")
    # Same private null-sink configuration as current Stock launcher, no game
    # or audio source is started, no system daemon modified.
    with tempfile.TemporaryDirectory(prefix="mmc-stock-audio-") as t:
        p=pathlib.Path(t);cookie=p/"cookie";cookie.write_bytes(os.urandom(256));cookie.chmod(0o600)
        config=p/"client.conf";config.write_text("autospawn = no\n")
        penv={"HOME":t,"XDG_RUNTIME_DIR":t,"XDG_CONFIG_HOME":t,"LANG":"C","PULSE_RUNTIME_PATH":t,"PULSE_STATE_PATH":t,
             "PULSE_SERVER":"unix:"+str(p/"native"),"PULSE_COOKIE":str(cookie),"PULSE_CLIENTCONFIG":str(config)}
        args=[tools["pulseaudio"],"-n","--daemonize=no","--exit-idle-time=-1","--use-pid-file=no","--log-target=stderr",
              "--disallow-exit=yes","--disallow-module-loading=yes",
              "--load=module-native-protocol-unix socket="+str(p/"native")+" auth-cookie="+str(cookie)+" auth-cookie-enabled=true",
              "--load=module-null-sink sink_name=mmc_stock sink_properties=device.description=MMCTest rate=48000 channels=2"]
        with os.fdopen(os.open(out / "pulse-probe.stderr", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as err:
            proc=subprocess.Popen(args,env=penv,cwd=p,stdout=subprocess.DEVNULL,stderr=err,start_new_session=True)
            try:
                until=time.monotonic()+6;ok=False
                while time.monotonic()<until and proc.poll() is None:
                    q=subprocess.run([tools["pactl"],"--format=json","list","sinks"],env=penv,cwd=p,capture_output=True,timeout=2)
                    if q.returncode==0:
                        rows=json.loads(q.stdout)
                        if len(rows)==1 and rows[0]["name"]=="mmc_stock" and rows[0]["driver"]=="module-null-sink.c" and rows[0]["mute"] is False:
                            ok=True;break
                    time.sleep(.08)
                if not ok:raise ValueError("owned private Pulse null sink preflight failed")
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    try:proc.wait(timeout=4)
                    except subprocess.TimeoutExpired:proc.kill();proc.wait(timeout=4)
    return {"authenticated_xvfb":True,"actual_egl_llvmpipe":graphics,"private_pulse_null_sink":True,"game_audio_qualified":False}


def verify_linux_stock_graphics(output):
    """Actual local software EGL pixel and private Pulse sink; no game or audio playback."""
    import platform
    from port_stock_inputs import _code_input_private_root, _private_directory
    if sys.platform != "linux" or platform.machine() != "x86_64":
        raise ValueError("exact Linux x86-64 graphical capability mode required")
    output = Path(output).absolute()
    parent = _code_input_private_root(output.parent)
    if output.parent != parent or os.path.lexists(output):
        raise ValueError("new canonical private graphical capability output required")
    _private_directory(output)
    output.mkdir(mode=0o700, exist_ok=False)
    result = {"status": "failed", "phase": "private-graphics-output", "runtime_ready": False,
              "stock_gameplay_qualified": False, "game_audio_qualified": False}
    def phase(label, **facts):
        result.update(phase=label, **facts)
    def record():
        raw = (json.dumps(result, sort_keys=True, separators=(",", ":")) + "\n").encode()
        with os.fdopen(os.open(output / "graphics-capability-terminal.json",
                               os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as file:
            file.write(raw); file.flush(); os.fsync(file.fileno())
    known_checks = {"required graphical/audio executables missing", "exact reviewed graphics probe mismatch",
                    "bounded actual graphics evidence streams required", "actual authenticated Xvfb EGL llvmpipe preflight failed",
                    "duplicate graphics evidence field", "actual graphics evidence object required",
                    "actual authenticated software-renderer evidence mismatch", "owned private Pulse null sink preflight failed"}
    try:
        with tempfile.TemporaryDirectory(prefix="mmc-graphics-local-", dir=output) as tmp:
            env = {"PATH": "/usr/local/bin:/usr/bin:/bin", "HOME": tmp, "TMPDIR": tmp, "LANG": "C", "LC_ALL": "C"}
            result.update(_runtime_graphic_probe(output, env, phase))
        result.update(status="actual_linux_graphical_capability_pass", phase="complete")
    except Exception as exc:
        result["error_type"] = type(exc).__name__
        if isinstance(exc, ValueError) and str(exc) in known_checks:
            result["failed_check"] = str(exc)
        record()
        raise RuntimeError("actual Linux graphical capability failed; see private bounded phase receipts") from None
    record()
    return result


# Match the native failure receipt and diagnose display budget.
_MAX_REPLIES = 3
_REPLY_CHARS = 240
_PRIVATE = re.compile(r"://|password|passwd|credential|authorization|bearer |secret|token|cookie|api[_-]?key", re.I)
_NUMBER = r"[-+]?\d+(?:\.\d+)?(?:[eE][-+]?\d+)?[bBsSlLfFdD]?"
_DATA = re.compile(r"(?<=has the )following (?:entity|block|storage) data: "
                   rf"(?:true|false|{_NUMBER}|\[{_NUMBER}, {_NUMBER}, {_NUMBER}\])\Z")
_FEEDBACK = re.compile(r"Test (?:passed|failed)(?:\. Count: \d+)?|The game time is \d+ tick\(s\)")
_REJECTIONS = ("No entity was found", "No player was found", "That position is not loaded",
               "Unknown command", "Unknown or incomplete command", "Incorrect argument",
               "Invalid argument", "Invalid NBT path element", "Could not set the block")


def _feedback(output):
    """Keep only known server feedback. Command output can also contain chat, arbitrary NBT or logs."""
    for line in reversed(output):
        if len(line) > _REPLY_CHARS or not line.isprintable() or _PRIVATE.search(line):
            continue
        if match := _DATA.search(line):
            yield match[0]
        elif _FEEDBACK.fullmatch(line):
            yield line
        elif prefix := next((p for p in _REJECTIONS if line.startswith(p)), None):
            yield prefix
        elif line.startswith("Found no elements matching ") and "harness_fence_" not in line:
            yield "Found no elements matching"
        elif line.startswith("Can't get ") and line.endswith("tag doesn't exist"):
            yield "tag doesn't exist"


def _output(row):
    result = row.get("result")
    lines = result.get("output") if isinstance(result, dict) else None
    if isinstance(lines, list) and all(isinstance(line, str) for line in lines):
        return lines


def _earlier_reads(steps, index):
    # Silent execute chains often follow explicit readbacks and a gametime fence.
    # Never carry an old observation across a write, client action, tick or restart.
    condition = steps[index]["step"].partition(" run ")[0]
    for i in range(index - 1, -1, -1):
        row = steps[i]
        text = row["step"]
        if row.get("status") != "PASS":
            break
        if re.match(r"expect\s", text) or text in ("cmd time query gametime", "probe time query gametime"):
            continue
        query = re.fullmatch(r"(?:cmd|probe) data get (entity \w+|block -?\d+ -?\d+ -?\d+) ([\w.]+)", text)
        if not query:
            break
        if len(text) > _REPLY_CHARS or _PRIVATE.search(text):
            continue
        field = rf"(?:if|unless) data {re.escape(query[1])} \{{?{re.escape(query[2])}(?:[:\[. ]|$)"
        if not re.search(field, condition):
            continue
        output = _output(row)
        if output and len(output) == 1:
            reply = next(_feedback(output), None)
            if reply and reply.startswith(f"following {query[1].split()[0]} data:"):
                yield f"Earlier {query[1]} {query[2]}: {reply}"


def _console_context(steps, index):
    failed = steps[index]
    if failed.get("status") != "FAIL":
        return {}
    if re.match(r"expect\s", failed["step"]):
        if (not index or steps[index - 1].get("status") != "PASS"
                or not str(failed.get("detail")).startswith("console did not match ")):
            return {}
        index -= 1
    source = steps[index]
    if not re.match(r"(?:cmd|probe)\s", source["step"]) or _PRIVATE.search(source["step"]):
        return {}
    output = _output(source)
    if output is None:
        return {}
    console = dict(output_lines=len(output))
    if type(source.get("line")) is int:
        console["line"] = source["line"]
    if re.match(r"start(?:\s|$)", steps[0]["step"]) and steps[0].get("status") == "PASS":
        console["boot"] = 1 + sum(1 for i in range(index) if steps[i].get("status") == "PASS"
                                  and re.match(r"restart(?:\s|$)", steps[i]["step"]))
    # A command's fenced output is narrower than the harness's entire expect window.
    samples = _feedback(output)
    if not output and re.match(r"(?:cmd|probe)\s+/?(?:minecraft:)?execute\s", source["step"]):
        samples = _earlier_reads(steps, index)
    replies = []
    for reply in samples:
        if len(reply) <= _REPLY_CHARS and reply not in replies:
            replies.append(reply)
            if len(replies) == _MAX_REPLIES:
                break
    return dict(console=console, replies=replies) if replies else dict(console=console)


def outcome(data, code, trial=None):
    """A launcher exit or a stray PASS line cannot stand in for an actual client interaction."""
    steps = data.get("steps") if isinstance(data, dict) else None
    if not isinstance(steps, list) or not all(isinstance(s, dict) and isinstance(s.get("step"), str) for s in steps):
        raise ValueError("invalid client harness report")
    completed = [s for s in steps if s.get("status") == "PASS"]
    played = any(s["step"].startswith(("client ", "client-step ")) for s in completed)
    passed = (not code and data.get("status") == "PASS" and played
              and len(completed) == len(steps) and not data.get("error"))
    result = dict(status="passed" if passed else "failed", steps=len(completed),
                  total_steps=len(steps), run=data.get("directory"))
    if not passed:
        index = next((i for i, s in enumerate(steps) if s.get("status") not in ("PASS", "NOT_RUN")), len(steps))
        step = steps[index] if index < len(steps) else {}
        reason = step.get("detail") or data.get("error") or (
            f"client harness exited with {code}" if code else "incomplete client run")
        result["first"] = dict(line=step.get("line"), phase="client", step=step.get("step", "client launch"),
                               reason=str(reason)[:800])
        if step:
            previous = next((s for s in reversed(steps[:index]) if s.get("status") == "PASS"), None)
            if previous and not _PRIVATE.search(previous["step"]) and previous["step"][:300].isprintable():
                result["first"]["previous"] = previous["step"][:300]
            result["first"].update(_console_context(steps, index))
        pre_ready = ("client launcher exited before readiness" in str(reason)
                     or "client readiness deadline exceeded" in str(reason))
        narrator_render = (step.get("step") == "client assert_no_render_errors" and
                           str(reason) == "ASSERTION: Render diagnostics: [ERROR com.mojang.text2speech.Narrator: Error while loading the narrator]")
        if (not step or "client disconnected" in str(reason) or "client reply deadline" in str(reason)
                or pre_ready or narrator_render):
            if signal := launcher_signal(trial, result["run"], before_first_readiness=pre_ready and not played,
                                         narrator_render_failure=narrator_render):
                result["first"]["launcher_signal"] = signal
    return result


def prior_context(trial, directory, scene, first):
    """Recover only diagnostic fields from this case's retained report, without replaying it."""
    from importer_cohort import read_json
    run = _trial_run(trial, directory)
    if not run or not isinstance(first, dict):
        return {}
    try:
        report = read_json(port_jar.safe_path(run / "report.json"))
        if (type(first.get("line")) is not int or not first.get("step") or not first.get("reason")
                or not isinstance(report, dict) or report.get("directory") != directory
                or report.get("scenario") != str(scene) or report.get("status") not in ("FAIL", "BLOCKED")):
            return {}
        saved = outcome(report, 0, trial).get("first", {})
        if type(saved.get("line")) is not int or any(saved.get(k) != first[k] for k in ("step", "line", "reason")):
            return {}
        return {k: saved[k] for k in ("previous", "console", "replies", "launcher_signal") if k in saved}
    except FileNotFoundError:
        reason = str(first.get("reason"))
        if ("client disconnected" in reason or "client reply deadline" in reason
                or "client launcher exited before readiness" in reason or "client readiness deadline exceeded" in reason):
            # Without the retained typed first-boot report, do not attach a
            # graphics-specific diagnosis to an ambiguous later launch.
            if signal := launcher_signal(trial, directory):
                return dict(launcher_signal=signal)
        return {}
    except (OSError, ValueError, RuntimeError):
        return {}


def run(row, root, server, bot, harness, env, port):
    path = port_actions.TESTS / "client" / (row["scenario"] + ".txt")
    record = root / "reports" / (row["scenario"] + ".json")
    row["directory"] = str(record)
    start = time.monotonic()
    try:
        if port_server.digest(port_jar.safe_path(path)) != row["sha256"]:
            raise ValueError("client fixture changed after selection")
        port_jar.safe_path(record.parent, directory=True).mkdir(parents=True, exist_ok=True)
        command = port_server.client_command(harness, path, server, bot, root / "mods", port, root / "runs")
        with record.open("xb") as output, record.with_suffix(".log").open("xb") as stderr:
            result = subprocess.run(command, env=dict(env, MODDEDMC_TESTKIT_RIGS="1" if row["rigs"] else "0"),
                                    cwd=port_trial.ROOT, stdout=output, stderr=stderr)
        if port_server.digest(path) != row["sha256"]:
            raise ValueError("client fixture changed during run")
        row.update(outcome(harness_report(record, record.with_suffix(".log"), result.returncode),
                           result.returncode, root / "runs"))
    except (OSError, ValueError, RuntimeError) as error:
        row.update(status="failed", first=dict(step="client harness", reason=f"{error}. See {record.with_suffix('.log')}"))
    row["seconds"] = round(time.monotonic() - start, 2)


def _uses_client_config(row):
    path = port_actions.TESTS / "client" / (row["scenario"] + ".txt")
    try:
        raw = port_jar.safe_path(path).read_bytes().decode("utf-8-sig")
    except OSError:
        return True
    return uses_client_config(raw)


def uses_client_config(raw):
    return bool(re.search(r"(?m)^\s*client-config(?:-file)?\s+", raw))


def run_batch(rows, root, server, bot, harness, env, port):
    """Retain diagnostic warm runs; final qualification needs authenticated per-case launch authority."""
    paths = []
    batch_record = root / "reports" / f"batch-{port}.json"
    start = time.monotonic()
    try:
        for row in rows:
            path = port_actions.TESTS / "client" / (row["scenario"] + ".txt")
            if port_server.digest(port_jar.safe_path(path)) != row["sha256"]:
                raise ValueError(f"{row['scenario']}: client fixture changed after selection")
            record = root / "reports" / (row["scenario"] + ".json")
            row["directory"] = str(record)
            port_jar.safe_path(record.parent, directory=True).mkdir(parents=True, exist_ok=True)
            paths.append(path)
        batch_record.parent.mkdir(parents=True, exist_ok=True)
        command = port_server.client_batch_command(harness, paths, server, bot, root / "mods", port, root / "runs")
        rigs_flag = "1" if rows[0]["rigs"] else "0"
        with batch_record.open("xb") as output, batch_record.with_suffix(".log").open("xb") as stderr:
            result = subprocess.run(command, env=dict(env, MODDEDMC_TESTKIT_RIGS=rigs_flag),
                                    cwd=port_trial.ROOT, stdout=output, stderr=stderr)
        reports = harness_report(batch_record, batch_record.with_suffix(".log"), result.returncode)
        if not isinstance(reports, list) or len(reports) != len(rows):
            raise ValueError("invalid client-batch harness report count")
        elapsed = round((time.monotonic() - start) / len(rows), 2)
        for row, path, data in zip(rows, paths, reports):
            if port_server.digest(path) != row["sha256"]:
                raise ValueError(f"{row['scenario']}: client fixture changed during run")
            record = root / "reports" / (row["scenario"] + ".json")
            record.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
            row.update(outcome(data, result.returncode, root / "runs"))
            row["warm_observation"] = dict(qualification="exploratory",
                                           aggregate_exit=result.returncode,
                                           reported_status=data.get("status"))
            if row["status"] == "passed":
                row.update(status="failed", first=dict(
                    step="warm client evidence",
                    reason="exploratory warm run; authenticated per-case launch and fresh equivalence required"))
            row["seconds"] = elapsed
    except (OSError, ValueError, RuntimeError) as error:
        elapsed = round((time.monotonic() - start) / max(1, len(rows)), 2)
        for row in rows:
            if row.get("status") == "pending":
                row.update(status="failed",
                           first=dict(step="client-batch harness",
                                      reason=f"{error}. See {batch_record.with_suffix('.log')}"),
                           seconds=elapsed)


def preflight_syntax(rows, harness):
    """A late parser error in client-batch discards the entire batch's stdout report."""
    from importer_cohort import stock_syntax
    selected = []
    for row in rows:
        path = port_actions.TESTS / "client" / (row["scenario"] + ".txt")
        try:
            if port_server.digest(port_jar.safe_path(path)) != row["sha256"]:
                raise ValueError("client fixture changed after selection")
            check_client_actions(path.read_text(encoding="utf-8-sig").splitlines(), row["scenario"])
            selected.append((row, path))
        except (OSError, ValueError, RuntimeError) as error:
            row.update(status="blocked", reason=str(error)[:800])

    def validate(group):
        try:
            stock_syntax(harness, [path for _, path in group], port_trial.ROOT)
        except PermissionError:
            raise
        except (OSError, ValueError, subprocess.TimeoutExpired) as error:
            message = str(error).partition("\nmoddedmc-harness run ")[0]
            if message.endswith("unknown subcommand validate-client"):
                raise ValueError(f"update {harness} to support validate-client") from error
            # The parser stops at the first error. Split only rejected groups,
            # including command lines too long for the host, until each case is known.
            if len(group) > 1:
                middle = len(group) // 2
                validate(group[:middle])
                validate(group[middle:])
                return
            if _PRIVATE.search(message):
                message = "Check this fixture locally with moddedmc-harness validate-client"
            row, _ = group[0]
            row.update(status="blocked", reason=message[:800])

    if selected:
        validate(selected)


def check_packaged_screens(rows, packages):
    for row in rows:
        if row["status"] == "pending" and row.get("required_screens"):
            try:
                port_screen_art.check_screens(row["required_screens"], packages)
            except ValueError as error:
                row.update(status="blocked", reason=str(error)[:800])


def verify(entries, args):
    report = select(entries, args)
    port_checks.retry_cases(report, getattr(args, "retry_from", None))
    preflight(report["cases"], report["dependencies"], args.verify_client)
    if not args.release_art and args.verify_client is not None:
        check_packaged_screens(report["cases"], [args.verify_client / f"{name}.mmc" for name in report["dependencies"]])
    if not args.json:
        port_checks.retry_scope(report)
    if args.list_scenarios:
        counts = Counter(r["status"] for r in report["cases"])
        report["counts"] = dict(counts)
        if args.json:
            print(json.dumps(report, sort_keys=True))
        else:
            for row in report["cases"]:
                print(row["scenario"], row.get("reason") or ", ".join(row["namespaces"]) or "explicit")
            print(f"{counts['pending']} available, {counts['blocked']} blocked with {', '.join(report['dependencies'])}")
        return int(bool(counts["blocked"]))
    runnable = [row for row in report["cases"] if row["status"] != "blocked"]
    if runnable:
        server, bot = port_trial.binaries(args)
        harness = server.with_name("moddedmc-harness" + server.suffix)
        launcher = port_trial.ROOT / "scripts/client.ps1"
        for path in (harness, launcher):
            if not path.is_file():
                raise ValueError(f"missing client input {path}")
        if not 1024 <= args.port_number < 65535:
            raise ValueError("client harness requires --port-number from 1024 to 65534")
        preflight_syntax(runnable, harness)
        runnable = [row for row in runnable if row["status"] != "blocked"]
    parent = port_trial.ROOT / "cache/port-trials"
    parent.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="client-", dir=parent))
    path = root / "results.json"

    def save():
        path.write_text(json.dumps(report, sort_keys=True, indent=2) + "\n", encoding="utf-8")

    print(f"Client results: {path}", flush=True, file=sys.stderr if args.json else sys.stdout)
    if not runnable:
        report["status"] = "failed"
        save()
        if args.json:
            print(json.dumps(report, sort_keys=True))
        else:
            for row in report["cases"]:
                port_checks.show_case(row)
        return 1
    if args.verify_client is None:
        failures = port_trial.build_workspace_mods(root, report["dependencies"])
        if failures:
            raise RuntimeError("; ".join(f"{n}: {why}" for n, why in failures.items()))
        report["built"] = sorted(report["dependencies"])
    else:
        (root / "mods").mkdir()
        for name in report["dependencies"]:
            port_probe.stage_package(name, root, args.verify_client, None)
    packages = [root / "mods" / f"{name}.mmc" for name in report["dependencies"]]
    files = [server, bot, harness, launcher, *packages]
    if port_checks.boot_dependencies(root / "mods", report["dependencies"]) != report["dependencies"]:
        raise ValueError("client package dependencies changed after preflight")
    report["inputs"] = {p.name: port_server.digest(p) for p in files}
    report["status"] = "pending"
    assets = [r["jar"] for r in report["releases"]] if args.release_art else []
    env = dict(os.environ, MODDEDMC_PACKAGED_ASSETS_ONLY="0" if assets else "1",
               MODDEDMC_ASSET_JARS=os.pathsep.join(assets), MMC_CLIENT_WAIT="block")
    save()
    if not args.release_art:
        check_packaged_screens(runnable, packages)
        runnable = [row for row in runnable if row["status"] != "blocked"]
    if runnable:
        with port_capacity.batch_workers(args, len(runnable), "client", root, default=1) as jobs:
            _run_cases(report, args, root, server, bot, harness, env, runnable, jobs, save)
    if (any(port_server.digest(p) != report["inputs"][p.name] for p in files)
            or any(port_server.digest(Path(r["jar"])) != r["sha256"] for r in report["releases"])):
        report["reason"] = "client inputs changed during the batch"
    if any("warm_observation" in row for row in report["cases"]):
        report["qualification"] = "exploratory-warm"
    passed = all(row["status"] == "passed" for row in report["cases"]) and "reason" not in report
    report["status"] = "client checks passed" if passed else "failed"
    save()
    if passed:
        port_prune.prune_payloads(root / "runs")
    if args.json:
        print(json.dumps(report, sort_keys=True))
    else:
        print(report.get("reason", report["status"]))
    return int(not passed)


def _run_cases(report, args, root, server, bot, harness, env, runnable, jobs, save):
    if jobs > 1 and sys.platform.startswith("linux") and not env.get("MMC_CLIENT_SLOTS"):
        env["MMC_CLIENT_SLOTS"] = str(min(jobs, 16))
    warm_client = bool(getattr(args, "warm_client", False) or os.environ.get("MMC_PORT_WARM_CLIENT", "").strip() == "1")
    if warm_client and len(runnable) > 1:
        if not args.json:
            for row in report["cases"]:
                if row["status"] == "blocked":
                    port_checks.show_case(row)
        solo = []
        by_rigs = {False: [], True: []}
        for row in runnable:
            if _uses_client_config(row):
                solo.append(row)
            else:
                by_rigs[bool(row["rigs"])].append(row)
        tasks = []
        for rigs_flag in (False, True):
            group = by_rigs[rigs_flag]
            if len(group) == 1:
                solo.append(group[0])
            elif len(group) > 1:
                chunks = min(jobs, len(group))
                for idx in range(chunks):
                    chunk = group[idx::chunks]
                    if len(chunk) == 1:
                        solo.append(chunk[0])
                    else:
                        tasks.append(("batch", chunk))
        for row in solo:
            tasks.append(("solo", [row]))
        next_port = args.port_number
        scheduled = []
        for kind, items in tasks:
            stride = len(items) * 2
            if next_port + stride - 1 > 65535:
                raise ValueError("port range exhausted for warm client batches")
            scheduled.append((kind, items, next_port))
            next_port += stride
        io_lock = threading.Lock()

        def exec_task(spec):
            kind, items, base_port = spec
            if kind == "batch":
                run_batch(items, root, server, bot, harness, env, base_port)
            else:
                run(items[0], root, server, bot, harness, env, base_port)
            with io_lock:
                save()
                if not args.json:
                    for item in items:
                        port_checks.show_case(item)

        workers = min(jobs, len(scheduled))
        if workers <= 1:
            for spec in scheduled:
                exec_task(spec)
        else:
            with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
                list(pool.map(exec_task, scheduled))
    elif jobs == 1 or len(runnable) <= 1:
        for row in report["cases"]:
            if row["status"] != "blocked":
                run(row, root, server, bot, harness, env, args.port_number)
                save()
            if not args.json:
                port_checks.show_case(row)
    else:
        if not args.json:
            for row in report["cases"]:
                if row["status"] == "blocked":
                    port_checks.show_case(row)
        io_lock = threading.Lock()

        def run_one(row, port):
            run(row, root, server, bot, harness, env, port)
            with io_lock:
                save()
                if not args.json:
                    port_checks.show_case(row)

        port_capacity.run_on_ports(runnable, jobs, args.port_number, 2, run_one)
