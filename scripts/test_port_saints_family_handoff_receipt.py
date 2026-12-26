import hashlib
import unittest

from saints_family_handoff_receipt import CHILDREN, MARKERS, verify

PACKAGE_HASH = "a" * 64
LOG = "".join(
    f"[mods] SHA256 {PACKAGE_HASH.upper()} saints-dragons.mmc\n"
    f"[scenario] packaged-assets-only=1 boot={boot}\n"
    for boot in (1, 2, 3)
).encode()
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


def marker(name):
    return f"> await-cmd 15 {name}$ && execute if entity @e[tag=check] run say {name}\n  ok: [Server] {name}\n"


def complete(cold=None):
    if cold is None:
        cold = IDS
    text = "> start\n" + marker(MARKERS[0]) + "> stop\n"
    text += "> start\n" + marker(MARKERS[1])
    for child in CHILDREN:
        text += age(child) + uuid(child)
    text += marker(MARKERS[2]) + "> stop\n> start\n"
    for child in CHILDREN:
        text += uuid(child, cold[child])
    text += marker(MARKERS[3]) + "> stop\n"
    text += f"[scenario] packaged-assets-only: 3 complete normal boots, 0 local asset JAR admission/failure lines, log SHA256={DIGEST}\n"
    return text + "all checks passed; log: own/scenario.log\n"

class FamilyReceiptTests(unittest.TestCase):
    def test_actual_identity_and_age_shape(self):
        identities, ages = verify(complete(), LOG, PACKAGE_HASH)
        self.assertEqual(identities, IDS)
        self.assertEqual(ages, dict.fromkeys(CHILDREN, 23996))

    def test_changed_duplicate_or_missing_child(self):
        changed = dict(IDS)
        changed[CHILDREN[-1]] = (1, 2, 3, 4)
        with self.assertRaises(ValueError):
            verify(complete(changed), LOG, PACKAGE_HASH)
        duplicate = complete().replace(uuid(CHILDREN[-1]), uuid(CHILDREN[-1], IDS[CHILDREN[0]]))
        zero = complete().replace(uuid(CHILDREN[0]), uuid(CHILDREN[0], (0, 0, 0, 0)))
        for bad in (duplicate, zero, complete().replace(uuid(CHILDREN[0]), "", 1)):
            with self.assertRaises(ValueError):
                verify(bad, LOG, PACKAGE_HASH)

    def test_missing_birth_age_marker_or_actual_ack(self):
        for bad in (complete().replace(age(CHILDREN[0]), "", 1),
                    complete().replace(age(CHILDREN[0]), age(CHILDREN[0], 23899), 1),
                    complete().replace(f"  ok: [Server] {MARKERS[1]}\n", "", 1),
                    complete().replace("  ok: Ravager has the following entity data: [I;", "not-ok [I;", 1)):
            with self.assertRaises(ValueError):
                verify(bad, LOG, PACKAGE_HASH)

    def test_markers_and_child_reads_must_be_in_real_boot(self):
        base = complete()
        # Every marker, UUID and hash can be intact and ordered but in a
        # different boot. Such a transcript is not cold-before/after proof.
        bad = base.replace("> stop\n> start\n" + marker(MARKERS[1]),
                           marker(MARKERS[1]) + "> stop\n> start\n", 1)
        with self.assertRaises(ValueError):
            verify(bad, LOG, PACKAGE_HASH)
        bad = base.replace(marker(MARKERS[2]) + "> stop\n> start\n",
                           marker(MARKERS[2]), 1).replace(marker(MARKERS[3]), "> stop\n> start\n" + marker(MARKERS[3]), 1)
        with self.assertRaises(ValueError):
            verify(bad, LOG, PACKAGE_HASH)
        bad = base.replace(marker(MARKERS[1]), "  ok: [Server] " + MARKERS[1] + "\n", 1)
        with self.assertRaises(ValueError):
            verify(bad, LOG, PACKAGE_HASH)

    def test_all_three_actual_boot_package_digests(self):
        line = f"[mods] SHA256 {PACKAGE_HASH.upper()} saints-dragons.mmc\n".encode()
        split = LOG.split(line)
        changed = line.join(split[:2]) + f"[mods] SHA256 {'b' * 64} saints-dragons.mmc\n".encode() + line.join(split[2:])
        missing = line.join(split[:2]) + line.join(split[2:])
        for bad_log in (changed, missing):
            recomputed = hashlib.sha256(bad_log).hexdigest()
            with self.assertRaises(ValueError):
                verify(complete().replace(DIGEST, recomputed), bad_log, PACKAGE_HASH)

    def test_packaged_only_exact_normal_receipts(self):
        for bad in (complete().replace(DIGEST, "0" * 64),
                    complete().replace("all checks passed; log:", "passed:"),
                    complete().replace("> stop\n", "", 1)):
            with self.assertRaises(ValueError):
                verify(bad, LOG, PACKAGE_HASH)


if __name__ == "__main__":
    unittest.main()
