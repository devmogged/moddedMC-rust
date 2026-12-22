"""Exercise only the source-trace boundary; this does not register a native actor."""

import math
import struct
import unittest

import port_entity_age_geometry as age

OWNER = "example/Duck"
PARENT = age.ANIMAL
BODY = [
    ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("INVOKESPECIAL", PARENT, age.NAME, age.DESC),
    ("STORE", "2"), ("LOAD", "0"), ("INVOKEVIRTUAL", OWNER, "isBaby", "()Z"), ("IFEQ", "11"),
    ("LOAD", "2"), ("FLOAT", "1.75"), ("INVOKEVIRTUAL", age.DIMENSIONS, "scale", f"(F)L{age.DIMENSIONS};"),
    ("GOTO", "12"), ("LOAD", "2"), ("ARETURN",),
]


def class_header(flags, *, duplicate=False, name=age.NAME):
    """Minimal flags-table fixture, not an executable class or a replacement for the JDK."""
    text = [name.encode(), age.DESC.encode()]
    constants = b"".join(b"\1" + struct.pack(">H", len(item)) + item for item in text)
    method = struct.pack(">HHHH", flags, 1, 2, 0)
    methods = method * (2 if duplicate else 1)
    return (b"\xca\xfe\xba\xbe" + struct.pack(">HHH", 0, 65, 3) + constants
            + bytes(10) + struct.pack(">H", 2 if duplicate else 1) + methods + bytes(2))


class SourceAgeGeometry(unittest.TestCase):
    def test_known_chain_rejects_unproved_parents_and_bundled_or_versioned_bases(self):
        self.assertEqual(age.known_parent([PARENT], {}, set()), PARENT)
        tamable = age.entities.ENTITY + "TamableAnimal"
        for parent in ([], [tamable], [PARENT, tamable], [PARENT, PARENT]):
            self.assertIsNone(age.known_parent(parent, {}, set()))
        for base in age.BASICS:
            with self.subTest(base=base):
                self.assertIsNone(age.known_parent([PARENT], {("class", base + ".class"): "sealed"}, set()))
                self.assertIsNone(age.known_parent([PARENT], {}, {base}))
        self.assertIsNone(age.known_parent([tamable], {("class", PARENT + ".class"): "sealed"}, {PARENT}))

    def test_whole_true_and_false_paths(self):
        self.assertEqual(age.age_scale(BODY, OWNER, PARENT), 1.75)
        early = BODY[:11] + [("ARETURN",)] + BODY[12:]
        self.assertEqual(age.age_scale(early, OWNER, PARENT), 1.75)

    def test_wrong_receiver_branch_and_nonliteral_scale_stay_opaque(self):
        for i, op in (
            (2, ("LOAD", "2")), (3, ("INVOKESPECIAL", "example/Other", age.NAME, age.DESC)),
            (6, ("INVOKEVIRTUAL", OWNER, "isInWater", "()Z")), (7, ("IFNE", "11")),
            (7, ("IFEQ", "10")), (9, ("FLOAT", str(math.nan))), (9, ("FLOAT", "-1.75")),
            (9, ("FLOAT", "256")), (9, ("GETSTATIC", OWNER, "SCALE", "F")),
            (10, ("INVOKEVIRTUAL", age.DIMENSIONS, "scale", f"(FF)L{age.DIMENSIONS};")),
            (11, ("GOTO", "11")), (12, ("LOAD", "1")),
        ):
            with self.subTest(i=i, op=op):
                self.assertIsNone(age.age_scale(BODY[:i] + [op] + BODY[i+1:], OWNER, PARENT))
        self.assertIsNone(age.age_scale(BODY + [("NOP",)], OWNER, PARENT))

    def test_access_is_not_inferred_from_matching_body(self):
        self.assertEqual(age.method_access(class_header(0x0004)), "protected")
        self.assertEqual(age.method_access(class_header(0x0001)), "public")
        for flag in (0, 0x0002, 0x0008 | 0x0004, 0x0040 | 0x0001,
                     0x0100 | 0x0001, 0x0400 | 0x0004, 0x1000 | 0x0001):
            with self.subTest(flag=flag):
                self.assertIsNone(age.method_access(class_header(flag)))
        self.assertIsNone(age.method_access(class_header(4, duplicate=True)))
        self.assertIsNone(age.method_access(class_header(4, name="getDimensions")))
        with self.assertRaisesRegex(ValueError, "truncated class"):
            age.method_access(class_header(4)[:-4])

    def test_exact_registry_and_foreign_or_reassigned_fields(self):
        e = age.entities
        loader = e.ARCH
        root = ("example/TypeRegistries", "TYPES", f"L{loader};")
        field = ("example/Types", "DUCK", f"L{e.HOLDERS[loader]};")
        supplier = ("SUPPLIER", "example/Types", "lambda$static$0", f"()L{e.TYPE};")
        ns = ("STRING", "example")
        key = ("GETSTATIC", "net/minecraft/core/registries/Registries", "ENTITY_TYPE",
               "Lnet/minecraft/resources/ResourceKey;")
        init_root = [ns, key, ("INVOKESTATIC", loader, "create", f"({e.STRING}{key[3]})L{loader};"),
                     ("PUTSTATIC", *root), ("RETURN",)]
        args = e.STRING + f"L{e.JAVA_SUPPLIER};"
        got = [("GETSTATIC", *root), ("STRING", "duck"), supplier,
               ("INVOKEVIRTUAL", loader, "register", f"({args})L{e.HOLDERS[loader]};"),
               ("PUTSTATIC", *field), ("RETURN",)]
        root_method = root[0], "<clinit>", "()V"
        holder_method = field[0], "<clinit>", "()V"
        methods = {root_method: init_root, holder_method: got,
                   (root[0], "<register>", root[1]): [], (field[0], "<holder>", field[1]): []}
        self.assertEqual(age.registry_for("example:duck", field, supplier, methods), root)
        self.assertIsNone(age.registry_for("other:duck", field, supplier, methods))
        for key, value in [(root_method, init_root[:-1] * 2 + [("RETURN",)]),
                           (holder_method, got[:-1] + [("PUTSTATIC", *field), ("RETURN",)])]:
            with self.subTest(key=key):
                self.assertIsNone(age.registry_for("example:duck", field, supplier, methods | {key: value}))
