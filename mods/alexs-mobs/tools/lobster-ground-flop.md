# Lobster on dry ground

Alex’s Mobs [1.22.9 Lobster](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityLobster.java) is a bottom-walking water animal. The port’s cod carrier supplied a dry-land hop and sound that the original Lobster does not inherit. The old package reproduced both: its Lobster left the floor on 75 of 90 observations and played the cod flop sound.

The [paired Linux run](https://github.com/devmogged/moddedMC-rust/actions/runs/51851950324/job/160307175577) built the server, bot and package from application `a169b7e3` and engine `d73a49c9`. Its ordinary cod and Devil’s Hole Pupfish still hopped and played the cod sound. The opted-out Lobster never left the floor or played the sound, before and after restarting the same world. A Survival player also caught a rare, AI-enabled Lobster, restarted, and released it: the released Lobster kept its bucket identity and stayed grounded and silent in the dry pen. None of these tests resets a fish’s velocity to force the result.

Those four scenarios passed 71 checks. The same run also passed 37 Hawk sting checks. This is a Linux headless gameplay result, not a claim about Lobster walk animation, all fish, or all mod combinations. The exact package was `f3ba4a4f3e7e6ebd52dcf32e621eac8ee034f3ad6d553968faca150099a86748`.

[Engine #601](https://github.com/devmogged/mmc-engine/pull/601) merged at `1a62e65b` alongside other engine fixes. The draft pins that merged tree; its scoped CI must rebuild the pair and rerun all seven scenarios rather than transferring the historical result to the new pin.
