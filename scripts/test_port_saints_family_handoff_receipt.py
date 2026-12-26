import hashlib
import unittest

from saints_family_handoff_receipt import CHILDREN, MARKERS, verify

LOG = b"synthetic fixture log"
DIGEST = hashlib.sha256(LOG).hexdigest()
IDS = {child: (100 + i, -200 - i, 300 + i, 400 + i)
       for i, child in enumerate(CHILDREN)}


def uuid(child, identity=None):
    values = IDS[child] if identity is None else identity
    return (f"> await-cmd 15 following entity data: \\[I; && data get entity @e[tag={child},limit=1] UUID\n"
            + "  ok: Ravager has the following entity data: [I; " + ", ".join(map(str, values)) + "]\n")


def age(child, remaining=23996):
    return (f'> await-cmd 15 following entity data: 23996 && data get entity @e[tag={child},limit=1] data."saintsdragons:growth".remaining\n'
            + f"  ok: Ravager has the following entity data: {remaining}\n")


def complete(cold=None):
    if cold is None:
        cold = IDS
    text = f"> start\n  ok: [Server] {MARKERS[0]}\n> stop\n"
    text += f"> start\n  ok: [Server] {MARKERS[1]}\n"
    for child in CHILDREN:
        text += age(child) + uuid(child)
    text += f"  ok: [Server] {MARKERS[2]}\n> stop\n> start\n"
    for child in CHILDREN:
        text += uuid(child, cold[child])
    text += f"  ok: [Server] {MARKERS[3]}\n> stop\n"
    text += f"[scenario] packaged-assets-only: 3 complete normal boots, 0 local asset JAR admission/failure lines, log SHA256={DIGEST}\n"
    return text + "all checks passed; log: own/scenario.log\n"


class FamilyReceiptTests(unittest.TestCase):
    def test_actual_identity_and_age_shape(self):
        identities, ages = verify(complete(), LOG)
        self.assertEqual(identities, IDS)
        self.assertEqual(ages, dict.fromkeys(CHILDREN, 23996))

    def test_changed_duplicate_or_missing_child(self):
        changed = dict(IDS)
        changed[CHILDREN[-1]] = (1, 2, 3, 4)
        with self.assertRaises(ValueError):
            verify(complete(changed), LOG)
        duplicate = complete().replace(uuid(CHILDREN[-1]), uuid(CHILDREN[-1], IDS[CHILDREN[0]]))
        for bad in (duplicate, complete().replace(uuid(CHILDREN[0]), "", 1)):
            with self.assertRaises(ValueError):
                verify(bad, LOG)

    def test_missing_birth_age_marker_or_actual_ack(self):
        for bad in (complete().replace(age(CHILDREN[0]), "", 1),
                    complete().replace(age(CHILDREN[0]), age(CHILDREN[0], 23899), 1),
                    complete().replace(f"  ok: [Server] {MARKERS[1]}\n", "", 1),
                    complete().replace("  ok: Ravager has the following entity data: [I;", "not-ok [I;", 1)):
            with self.assertRaises(ValueError):
                verify(bad, LOG)

    def test_packaged_only_exact_normal_receipts(self):
        for bad in (complete().replace(DIGEST, "0" * 64),
                    complete().replace("all checks passed; log:", "passed:"),
                    complete().replace("> stop\n", "", 1)):
            with self.assertRaises(ValueError):
                verify(bad, LOG)


if __name__ == "__main__":
    unittest.main()
