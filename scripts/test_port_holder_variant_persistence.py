"""Bound the VariantHolder persistence recognizer without game or loader code."""

import unittest
from types import SimpleNamespace

import port_holder_variant_persistence as v

OWNER = "fixture/Animal"
PARENT = "fixture/Parent"
ROOT = "fixture/Registries", "ROOT", v.KEY
ACCESSOR = OWNER, "TRACKED", v.ACCESSOR
GET = OWNER, "getVariant", "()" + v.HOLDER
PUT = OWNER, "setVariant", f"({v.HOLDER})V"
SAVE, LOAD = (OWNER, v.SAVE, v.DESC), (OWNER, v.LOAD, v.DESC)
WRITE = OWNER, "writeKey", f"({v.TAG}{v.KEY})V"
MAP = OWNER, "keyForLocation", f"({v.LOC}){v.KEY}"
FIND = OWNER, "lookup", f"({v.KEY}){v.OPT}"
SLOT = ("GETSTATIC", *ACCESSOR)
FIELD = ("GETFIELD", OWNER, "entityData", "L" + v.DATA + ";")
KEY = ("STRING", "custom_variant")
START = [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1")]
CAPTURE = f"(L{OWNER};)"
IF = v.virtual(v.OPT, "ifPresent", f"({v.CONSUMER})V")


def normalized():
    head = [("INSTANCE",), ("LOAD", "0"), FIELD, SLOT]
    tables = {
        GET: [*head, v.virtual("L" + v.DATA + ";", "get", f"({v.ACCESSOR}){v.OBJECT}"),
              ("CHECKCAST", v.HOLDER[1:-1]), ("ARETURN",)],
        PUT: [*head, ("LOAD", "1"), v.virtual("L" + v.DATA + ";", "set", f"({v.ACCESSOR}{v.OBJECT})V"), ("RETURN",)],
        SAVE: [*START, ("INVOKESPECIAL", PARENT, v.SAVE, v.DESC), ("LOAD", "0"), v.virtual(*GET),
               v.iface(v.HOLDER, "unwrapKey", "()" + v.OPT), ("LOAD", "1"),
               ("LAMBDA", "accept", f"({v.TAG}){v.CONSUMER}", "STATIC", *WRITE), IF, ("RETURN",)],
        LOAD: [*START, ("INVOKESPECIAL", PARENT, v.LOAD, v.DESC), ("LOAD", "1"), KEY,
               v.virtual(v.TAG, "getString", f"({v.STR}){v.STR}"), v.static(v.LOC, "tryParse", f"({v.STR}){v.LOC}"),
               v.static(v.OPT, "ofNullable", f"({v.OBJECT}){v.OPT}"),
               ("LAMBDA", "apply", "()" + v.FN, "STATIC", *MAP), v.virtual(v.OPT, "map", f"({v.FN}){v.OPT}"),
               ("LOAD", "0"), ("LAMBDA", "apply", CAPTURE + v.FN, "VIRTUAL", *FIND),
               v.virtual(v.OPT, "flatMap", f"({v.FN}){v.OPT}"), ("LOAD", "0"),
               ("LAMBDA", "accept", CAPTURE + v.CONSUMER, "VIRTUAL", *PUT), IF, ("RETURN",)],
        WRITE: [("STATIC",), ("LOAD", "0"), KEY, ("LOAD", "1"), v.virtual(v.KEY, "location", "()" + v.LOC),
                v.virtual(v.LOC, "toString", "()" + v.STR), v.virtual(v.TAG, "putString", f"({v.STR}{v.STR})V"),
                ("RETURN",)],
        MAP: [("STATIC",), ("GETSTATIC", *ROOT), ("LOAD", "0"),
              v.static(v.KEY, "create", f"({v.KEY}{v.LOC}){v.KEY}"), ("ARETURN",)],
        FIND: [("INSTANCE",), ("LOAD", "0"), v.virtual(OWNER, "registryAccess", "()" + v.ACCESS), ("GETSTATIC", *ROOT),
               v.iface(v.ACCESS, "registryOrThrow", f"({v.KEY}){v.REG}"), ("LOAD", "1"),
               v.iface(v.REG, "getHolder", f"({v.KEY}){v.OPT}"), ("ARETURN",)],
    }
    sites = {k: [("PUBLIC",)] for k in (GET, PUT, SAVE, LOAD)}
    sites[SAVE].append(("SAM", "7", f"({v.OBJECT})V", f"({v.KEY})V"))
    sites[LOAD] += [("SAM", "8", f"({v.OBJECT}){v.OBJECT}", f"({v.LOC}){v.KEY}"),
                    ("SAM", "11", f"({v.OBJECT}){v.OBJECT}", f"({v.KEY}){v.OPT}"),
                    ("SAM", "14", f"({v.OBJECT})V", f"({v.REF})V")]
    return tables, sites


def prove(tables, sites):
    return v.callbacks(tables, sites, OWNER, PARENT, ACCESSOR, ROOT)


class HolderPersistenceTests(unittest.TestCase):
    def test_exact_write_and_optional_reload_of_same_value(self):
        result = prove(*normalized())
        self.assertEqual(result["nbt_string_key"], "custom_variant")
        self.assertEqual(result["holder_registry_field"], ROOT)
        self.assertEqual(result["accessor"], ACCESSOR)
        self.assertEqual(result["callbacks"], {"write": WRITE, "key": MAP, "lookup": FIND, "set": PUT})
        self.assertEqual(result["empty_resolution"], "no_post_super_variant_setter")
        self.assertEqual(result["native_persistence"], "not_generated")

    def test_different_tag_registry_or_accessor_and_nonoptional_read_are_unproven(self):
        for frame, position, wrong in (
            (WRITE, 2, ("STRING", "other_variant")),
            (MAP, 1, ("GETSTATIC", "fixture/Registries", "OTHER", v.KEY)),
            (FIND, 3, ("GETSTATIC", "fixture/Registries", "OTHER", v.KEY)),
            (PUT, 3, ("GETSTATIC", OWNER, "OTHER", v.ACCESSOR)),
            (LOAD, 7, v.static(v.LOC, "parse", f"({v.STR}){v.LOC}")),
            (LOAD, 13, v.virtual(v.OPT, "map", f"({v.FN}){v.OPT}")),
            (SAVE, 1, ("LOAD", "1")),
            (SAVE, 3, ("INVOKESPECIAL", "fixture/Foreign", v.SAVE, v.DESC)),
            (FIND, 5, ("LOAD", "0")),
        ):
            with self.subTest(frame=frame, position=position):
                tables, sites = normalized()
                tables[frame][position] = wrong
                self.assertIsNone(prove(tables, sites))

    def test_platform_shadows_are_rejected_before_zip_access(self):
        for path in (v.HOLDER[1:-1] + ".class", "META-INF/versions/25/" + v.TAG[1:-1] + ".class"):
            with self.subTest(path=path):
                release = SimpleNamespace(hashes={("class", path): "present"})
                self.assertEqual(v.reviewed(release, [{"consumers": [{"entity_class": OWNER}]}]), {})

    def test_foreign_callback_wrong_capture_private_and_stale_sam_are_refused(self):
        for frame, pos, index, wrong in ((SAVE, 8, 4, "fixture/Foreign"), (LOAD, 12, 2, "()" + v.FN),
                                         (LOAD, 15, 6, "(Ljava/lang/Object;)V")):
            with self.subTest(frame=frame, pos=pos):
                tables, sites = normalized()
                row = list(tables[frame][pos])
                row[index] = wrong
                tables[frame][pos] = tuple(row)
                self.assertIsNone(prove(tables, sites))
        for key in (SAVE, LOAD, GET, PUT):
            tables, sites = normalized()
            sites[key] = [row for row in sites[key] if row != ("PUBLIC",)]
            self.assertIsNone(prove(tables, sites))
        tables, sites = normalized()
        sites[LOAD].pop()
        self.assertIsNone(prove(tables, sites))
