"""Synthetic byte controls only; no server, assets, media or qualified runtime."""
import struct
import unittest

import verify as oracle

IDS = {name: index + 10 for index, name in enumerate(oracle.ITEMS)}
REGISTRY = {"version": 777, "clientbound": {"play": {
    "recipe_book_add": 75, "recipe_book_remove": 76, "system_chat": 124}}}


def vi(value):
    result = bytearray()
    while value > 127:
        result.append((value & 127) | 128)
        value >>= 7
    return bytes(result + bytes([value]))


def frame(packet, payload):
    return struct.pack(">iI", packet, len(payload)) + payload


def marker(name):
    value = (oracle.PREFIX + name).encode("ascii")
    return frame(124, b"\x08" + struct.pack(">H", len(value)) + value + b"\x00")


def slot(kind, item=0, count=1):
    if kind == 4:
        return vi(kind) + vi(item)
    if kind == 5:
        return vi(kind) + vi(item) + vi(count) + b"\x00\x00"
    return vi(kind)


def entry(display, kind, inputs, result, station, result_count=1, category=0):
    data = vi(display) + vi(kind)
    if kind == 0:
        data += vi(len(inputs))
    elif kind == 1:
        data += vi(2) + vi(2) + vi(4)
    for item in inputs:
        data += slot(4, item) if item is not None else slot(1)
    data += slot(5, result, result_count) + slot(4, station)
    if kind == 2:
        data += vi(200) + struct.pack(">f", 0.1)
    required = tuple(item for item in inputs if item is not None)
    data += vi(0) + vi(category) + b"\x01" + vi(len(required))
    for item in required:
        data += vi(2) + vi(item)
    return data


def catalog(revision, *, swap=False):
    table = IDS["crafting_table"]
    stonecutter = IDS["stonecutter"]
    startup = entry(0, 1, (90, 90, 90, 90), table, table)
    furnace = entry(1, 2, (91, None), 92, 93, category=5)
    ordinary = [startup, furnace] + [
        entry(i, 0, (90, 91), 95, table) for i in range(2, 1001)]
    cut_id, craft_id = (1002, 1001) if swap else (1001, 1002)
    cut = entry(cut_id, 3, (IDS["crying_obsidian"],),
                IDS["yellow_stained_glass" if revision == "a" else "cyan_stained_glass"],
                stonecutter, 2 if revision == "a" else 3, 10)
    craft = entry(craft_id, 0, (IDS["amethyst_shard"], IDS["clay_ball"]),
                  IDS["green_glazed_terracotta"], table, 2)
    return ordinary + ([craft, cut] if swap else [cut, craft]), startup, cut_id, cut, craft


def add(entries, replace=False, flags=3):
    body = vi(len(entries)) + b"".join(raw + bytes([flags]) for raw in entries) + bytes([replace])
    return frame(75, body)


def full(catalog_value, replace):
    entries = catalog_value[0]
    flags = 0 if replace else 3
    return add(entries[:600], replace, flags) + add(entries[600:], False, flags)


def initial(catalog_value, grant_first=False):
    startup = add([catalog_value[1]])
    sync = full(catalog_value, True)
    return startup + sync if grant_first else sync + startup


def controls(catalog_value):
    _, _, cut_id, cut, craft = catalog_value
    return {"give": add([cut]), "take": frame(76, vi(1) + vi(cut_id)),
            "regive": add([cut]), "craft": add([craft]), "missing": b""}


def phase_stream(markers, phases):
    return b"".join(phases[name] + marker(name) for name in markers)


def fixture():
    a, b, cold = catalog("a"), catalog("b", swap=True), catalog("b")
    primary = {"a_ready": initial(a), "a_all": full(a, False),
               "a_paid": add([a[0][2]]),  # legitimate unrelated vanilla unlock
               "b_ready": full(b, True), "b_all": full(b, False),
               "b_paid": b""}
    for prefix, book in (("a", a), ("b", b)):
        primary.update({prefix + "_" + key: value for key, value in controls(book).items()})
    wa = {"wa_ready": initial(a, True), "wa_all": full(a, False)}
    wb = {"wb_ready": initial(b), "wb_all": full(b, False)}
    c = {"c_ready": initial(cold), "c_all": full(cold, False)}
    c.update({"c_" + key: value for key, value in controls(cold).items()})
    return ({"revmain": primary, "revwarm_a": wa, "revwarm_b": wb, "revcold": c}, a, b, cold)


class RecipeRevisionReceipts(unittest.TestCase):
    def check(self, windows):
        return oracle.verify({name: phase_stream(oracle.CAPTURES[name], phases)
                              for name, phases in windows.items()}, REGISTRY, IDS)

    def test_valid_same_count_changed_result_and_display_ids(self):
        windows, _, _, _ = fixture()
        result = self.check(windows)
        self.assertEqual(result, {"a_count": 1003, "b_count": 1003,
                                  "a_cut": 1001, "b_cut": 1002, "cold_cut": 1001,
                                  "a_craft": 1002, "b_craft": 1001, "cold_craft": 1002})

    def test_same_count_stale_replace_append_and_wrong_removal(self):
        for phase in ("b_ready", "b_all", "b_take"):
            with self.subTest(phase=phase):
                windows, a, _, _ = fixture()
                windows["revmain"][phase] = (full(a, True) if phase == "b_ready"
                                               else full(a, False) if phase == "b_all"
                                               else controls(a)["take"])
                with self.assertRaises(ValueError):
                    self.check(windows)

    def test_extra_frame_malformed_notification_and_unknown_key_refusal(self):
        for phase, mode in (("a_give", "extra"), ("a_regive", "notify"),
                            ("a_missing", "unknown"), ("b_paid", "synthetic")):
            with self.subTest(phase=phase, mode=mode):
                windows, a, b, _ = fixture()
                if mode == "extra":
                    windows["revmain"][phase] += controls(a)["give"]
                elif mode == "notify":
                    windows["revmain"][phase] = add([a[3]], flags=2)
                elif mode == "unknown":
                    windows["revmain"][phase] = controls(a)["give"]
                else:
                    windows["revmain"][phase] = controls(b)["give"]
                with self.assertRaises(ValueError):
                    self.check(windows)

    def test_wrong_warm_cold_full_or_append_and_duplicate_marker(self):
        for name, phase in (("revwarm_a", "wa_all"), ("revwarm_b", "wb_ready"),
                            ("revcold", "c_ready")):
            with self.subTest(name=name):
                windows, a, b, _ = fixture()
                windows[name][phase] = (full(b, False) if phase == "wa_all" else initial(a))
                with self.assertRaises(ValueError):
                    self.check(windows)
        windows, _, _, _ = fixture()
        windows["revmain"]["a_give"] += marker("a_ready")
        with self.assertRaises(ValueError):
            self.check(windows)

    def test_complete_boundaries_and_marker_shape(self):
        with self.assertRaises(ValueError):
            oracle.read_add(b"\x80\x00\x00")  # noncanonical count
        with self.assertRaises(ValueError):
            oracle.read_remove(b"\x01\x01\x00")  # trailing data
        with self.assertRaises(ValueError):
            oracle.Reader(b"\x05\x01\x01\x01\x00").slot()  # component patch
        with self.assertRaises(ValueError):
            oracle.marker_payload(b"\x0a" + oracle.PREFIX.encode() + b"a_ready\x00")
        windows, _, _, _ = fixture()
        data = phase_stream(oracle.MAIN, windows["revmain"])
        with self.assertRaises(ValueError):
            oracle.collect(data[:-1], REGISTRY, oracle.MAIN)
        with self.assertRaises(ValueError):
            oracle.collect(data + frame(76, b"\x01\x01"), REGISTRY, oracle.MAIN)
        with self.assertRaises(ValueError):
            oracle.collect(data, {**REGISTRY, "version": 776}, oracle.MAIN)


if __name__ == "__main__":
    unittest.main()
