"""A crop-shaped handler alone cannot prove that its drop and reset agree."""

import unittest

import port_crop_interactions as harvest


def body(*, relative):
    h = harvest
    owner = "demo/Vegetable"
    age = ("GETSTATIC", owner, "AGE", h.crops.AGE)
    # Integer branch offsets in this table exclude the INSTANCE marker.
    ops = [("INSTANCE",), h.load(1), age,
           ("INVOKEVIRTUAL", h.STATE, "getValue", f"(L{h.PROP};)Ljava/lang/Comparable;"),
           ("CHECKCAST", "java/lang/Integer"), ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I"),
           ("STORE", "6"), h.load(6), ("INT", "7"), ("IF_ICMPNE", "56" if relative else "55"),
           ("INT", "1"), h.load(2), h.RAND, ("INT", "2"),
           ("INVOKEINTERFACE", h.RANDOM, "nextInt", "(I)I"), ("IADD",), ("STORE", "7"),
           h.load(2), h.load(3), ("NEW", h.STACK), ("DUP",),
           ("GETSTATIC", "demo/Items", "VEGETABLE", f"L{h.crops.DEFERRED_ITEM};"),
           ("INVOKEVIRTUAL", h.crops.DEFERRED_ITEM, "get", "()Ljava/lang/Object;"),
           ("CHECKCAST", h.crops.ITEM_LIKE), h.load(7),
           ("INVOKESPECIAL", h.STACK, "<init>", f"(L{h.crops.ITEM_LIKE};I)V"),
           ("INVOKESTATIC", owner, "popResource", f"(L{h.LEVEL};L{h.POS};L{h.STACK};)V"),
           h.load(2), ("ACONST_NULL",), h.load(3),
           ("GETSTATIC", h.SOUNDS + "SoundEvents", "SWEET_BERRY_BUSH_PICK_BERRIES", f"L{h.SOUNDS}SoundEvent;"),
           ("GETSTATIC", h.SOUNDS + "SoundSource", "BLOCKS", f"L{h.SOUNDS}SoundSource;"),
           ("FLOAT", "1.0"), ("FLOAT", "0.8"), h.load(2), h.RAND,
           ("INVOKEINTERFACE", h.RANDOM, "nextFloat", "()F"), ("FLOAT", "0.4"), ("FMUL",), ("FADD",),
           ("INVOKEVIRTUAL", h.LEVEL, "playSound",
            f"(L{h.PLAYER};L{h.POS};L{h.SOUNDS}SoundEvent;L{h.SOUNDS}SoundSource;FF)V"),
           h.load(2), h.load(3), h.load(1), age]
    ops += [h.load(6), ("INT", "3"), ("ISUB",)] if relative else [("INT", "4")]
    ops += [("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;"),
            ("INVOKEVIRTUAL", h.STATE, "setValue", f"(L{h.PROP};Ljava/lang/Comparable;)Ljava/lang/Object;"),
            ("CHECKCAST", h.STATE)]
    if relative:
        ops.append(("INVOKEVIRTUAL", h.LEVEL, "setBlockAndUpdate", f"(L{h.POS};L{h.STATE};)Z"))
    else:
        ops.extend([("INT", "2"), ("INVOKEVIRTUAL", h.LEVEL, "setBlock", f"(L{h.POS};L{h.STATE};I)Z")])
    ops += [("POP",), h.load(2), ("GETFIELD", h.LEVEL, "isClientSide", "Z"),
            ("INVOKESTATIC", h.RESULT, "sidedSuccess", f"(Z)L{h.RESULT};"), ("ARETURN",),
            *(h.load(i) for i in range(6)), ("INVOKESPECIAL", h.crops.CROP, "useWithoutItem", h.USE), ("ARETURN",)]
    return owner, ops


class GuardedCropInteraction(unittest.TestCase):
    def test_literal_and_relative_reset_keep_their_distinct_write_calls(self):
        for relative, update in ((False, {"method": "setBlock", "flags": 2}),
                                 (True, {"method": "setBlockAndUpdate"})):
            owner, ops = body(relative=relative)
            report = harvest.harvest_arm(owner, ops, 7)
            self.assertEqual((report["mature_age"], report["reset_age"], report["count"]), (7, 4, [1, 2]))
            self.assertEqual(report["update"], update)
            self.assertEqual(report["write_result"], "discarded")
            self.assertEqual(report["produce_field"], ("demo/Items", "VEGETABLE", f"L{harvest.crops.DEFERRED_ITEM};"))

    def test_wrong_branch_operand_sound_reset_or_fallback_gives_no_proof(self):
        owner, ops = body(relative=False)
        for i, wrong in (
            (9, ("IF_ICMPNE", "54")),
            (13, ("INT", "0")),
            (22, ("INVOKEVIRTUAL", "demo/Imposter", "get", "()Ljava/lang/Object;")),
            (24, harvest.load(6)),
            (32, ("FLOAT", "0.5")),
            (44, ("GETSTATIC", owner, "OTHER_AGE", harvest.crops.AGE)),
            (45, ("INT", "7")),
            (51, ("DUP",)),
            (60, harvest.load(3)),
        ):
            with self.subTest(edit=wrong):
                self.assertIsNone(harvest.harvest_arm(owner, [*ops[:i], wrong, *ops[i+1:]], 7))
        self.assertIsNone(harvest.harvest_arm(owner, ops, 5))

    def test_versioned_callback_holder_and_parent_are_not_selected(self):
        args = ("demo/Crop", "demo/Factory", ("demo/CropHolder", "demo/BlockRegistry"),
                "demo/ItemHolder", "demo/ItemRegistry")
        for name in ("demo/Crop", "demo/Factory", "demo/CropHolder", "demo/BlockRegistry",
                     "demo/ItemHolder", "demo/ItemRegistry", harvest.crops.CROP, harvest.crops.BLOCK):
            with self.subTest(versioned_class=name):
                hashes = {("class", f"META-INF/versions/25/{name}.class"): "shadow"}
                self.assertFalse(harvest.exact_class_set(harvest.versioned_classes(hashes), *args))
        self.assertTrue(harvest.exact_class_set({"demo/Unrelated"}, *args))
