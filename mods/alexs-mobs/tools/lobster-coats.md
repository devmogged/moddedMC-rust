# Lobster: source rig and six coat selectors

The native Lobster already sends a named variant; its cod carrier alone does not render the Lobster. When supplied the matching original assets **and** source checkout, the stager now generates a Companion model for the Lobster and connects its six server-side coat names to six individual textures. Nothing is downloaded by the stager. The red default, blue, yellow, red/blue, black and white textures come from the supplied pack, not placeholders.

The identities in the stager refer to upstream [ModelLobster](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/client/model/ModelLobster.java) and [RenderLobster](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/client/render/RenderLobster.java) plus the six texture Git objects at that revision. The renderer specifies a 0.25-block shadow. A changed model, renderer, or texture, or one missing texture, aborts staging without overwriting a previous pack.

## What has actually been checked

- Selected-asset and all-asset tests each check all six names, prevent duplicate textures, and reject changed or missing inputs. They use synthetic inputs with separate test identities.
- The two identified Java sources privately produced the 64 × 64 rig, 12 parts and 11 boxes. For a separate delivery test, six invented solid-colour textures replaced **only** the texture inputs under a test-only identity manifest. The normal packer produced a 2,903,387-byte standalone mod. A stock host served it to a bot, which fetched pack SHA-1 `8a2a6ed4a37ea11d1f169dc83e30290283b12899`. The model and all six invented textures survived byte-for-byte. No original textures or derived rig are bundled in this commit.
- A second private test used **the six exact original, 64 × 64 PNGs**. The release Git identities matched, the two source classes matched, and the normal packer produced an isolated 2,910,217-byte mod (SHA-256 `347e6e287209657cc8ca8f8577c60af94e7f710bc43a240d96fa9413c7dccbf8`). A fresh stock client bot fetched the server's pack (SHA-1 `ef4a3987a4b8454ddaf7b01c984f7a1ce8e9aaf6`). All six PNGs and the rig matched byte-for-byte. The supplied package-root `LICENSE.md` also matched the served `assets/alexs-mobs/moddedmc/notices/license.txt`. A loose text file under `assets/alexsmobs/licenses/` alone did not reach the client. Nothing in this test publishes the originals or establishes a right to redistribute them.
- A real headless server summoned the six **registered** Lobsters (not tagged vanilla cod) alongside a distinct ordinary cod. All six kept their UUID, exact seeded colour and species max health of 5 through restart; ordinary cod remained separate. 31 checks passed using the already-built stock host `acad8856` and the private package above. This checks the species data and persistence, not the pixels.
- **Not run:** `tests/client/alexs-mobs-lobster-coats.txt` against the supplied original textures in a real graphical client. It covers every colour, an ordinary cod that must keep its normal renderer, and the rare white coat after a restart. Until that passes this is not original visual parity. The next section tracks idle and walking channels independently of the static coat test. Attack/pinch animation remains separate.

### Stage just these visuals from supplied source

If you have permission to use the matching source and do not need unrelated items or audio, run:

```sh
python3 scripts/stage-alexs-mobs-assets.py --rig-only lobster --source /path/to/AlexsMobs-1.22.9 --out /path/to/lobster-coats.zip
```

This reads two reviewed model/renderer source files and six texture PNGs. It does not download anything, open a JAR or copy unrelated media. A mismatch leaves an existing output file unchanged. The ZIP contains just seven visual entries: the six textures and the generated rig. Supply the asset and native notices when packaging the private mod; this visual ZIP is not a ready-to-redistribute mod or proof of an applicable license. A private source-only run matched those seven entries byte-for-byte against the supplied-asset pack in the headless test above.


### Optional idle and walking animation (not a graphical pass)

The private source geometry supports eleven bounded additive channels: idle antennae and tail use the living render age; the legs, arms and body use the walk phase and walk amount. Both clocks belong to the rendered entity, not the world or the start of its named pose. The coefficients come from the matched Lobster model and the movement-scale rules in its Citadel 2.6.0 dependency. The pack never contains executable expressions.

The real Java/JUnit controls exercise a no-cycle model, repeated calls on the same material pass, base versus secondary materials, the baked pose, visibility and submitted server offsets. The graphical fixture deliberately separates rest from a controlled push; it does not claim that AI chose a route. Run `tests/client/alexs-mobs-lobster-rig-motion.txt` with the correctly packaged source rig, then `python3 scripts/check_alex_lobster_motion.py <client-report.json>`. A passing screenshot or descriptor alone is not an animation pass. The acceptance check compares eleven final observed bone components over multiple frames, including a stationary sample and real nonzero stride. Pinch/attack progression is not included.
