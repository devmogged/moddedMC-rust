# Quark Glow Lichen Growth native readiness

This authored **unrun** separate scene supplements the held single-
neighbor bonemeal source draft. It leaves its production source, the
dispatcher, and prior ordinary/pure controls unchanged. The Glimmering
Weald module receives only the explicit enabled setting.

Three separated small arenas have one source lichen on stone. The
first and Creative arenas each have exactly one eligible horizontal
neighbor: north air over sturdy stone. The other three immediate
neighbors are occupied stone; the diagonals and examined upper cells
remain air. The unsupported arena differs only by the missing floor
beneath its north air cell. There is no water. In the actual source,
the sole eligible set selects that one destination, then observed
source/support/destination preimages are checked before one transition.
No random selection outcome is guessed, and no stale multi-cell or
concurrent transaction guarantee is inferred.

The known ordinary bot use grammar comes from the existing native
spore-blossom, chorus and water-petal scenes. The north approach leaves
the path clear, uses the actual lichen outline top (0.375) at its
center, and aligns a standing player's eye (1.62) and yaw0/pitch29.5
with that point. Pinned d067 generated block.rs 474570–581/479099–105
resolves the custom state to its own registered block ID, not the
physical short-grass template, and shape-offset matching 474348–545
applies no vanilla random offset to that custom ID. The native
read-only `SelectedItemSlot` and marked inventory conditions confirm
the intended hand slot.

A real Survival use spends one from the marked stack of two and the
sole supported air cell becomes lichen. The same click is attempted
again with all four horizontal cells now occupied; it must retain the
marked last item and all observed cells. The separate unsupported-air
source is attempted using the same marked hand, and may not create a
new lichen or spend the item. The native BoneMealItem consumes only
after a successful crop hook or vanilla growth; this registered custom
block has no native Bonemeal validity override, and the water fallback
cannot apply in these air/stone fixtures. Failed attempts require the
ordinary bot-use acknowledgement and subsequent settled observations;
that alone is not an internal callback trace.

Finally the Creative control uses a different marked stack in another
selected hotbar slot. The sole eligible cell must grow, but the native
Creative restore leaves that item and the earlier paid stack intact.
All three prior/source/neighbor/diagonal/upper state checks are
retained. Read-only total counts test exact bone meal remaining; no
manual modification of resulting growth or paid stacks after the
initial setup. The verifier independently checks ordered conditioned
markers, exact unsuffixed raw slot counts, source identity, package boot
and copied config bytes. It does not itself replay block conditions or
prove an actual callback ran.

## Future verification (authorized isolated matched runtime only)

Use fresh exact-build native pack-dev host/bot and Quark package for
the held draft and engine gitlink, a private new world, unused game
and pack port pair and a supported existing disabled-updater/no-outbound
test environment. No external media, unrelated launcher, public relay
or weakened platform admission. With those exact builds available:

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-glow-lichen-growth-proof.txt -RunDir run/quark-glow-lichen-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
python tests/fixtures/quark-glow-lichen-growth-proof/verify.py run/quark-glow-lichen-proof
```

Use an actually available port pair, not automatically the example.
Require actual independent scenario PASS, exact input identities,
normal exit, raw log and copied config, including the read-only
conditional cell/stack/count checks. Synthetic receipt tests use invented
log lines only. They are not native gameplay/custody, original/reference
parity, atomicity, stale-state race, Creative or GUI acceptance.
No original or native game scene has been run by adding these files.
