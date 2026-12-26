package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class EntityPresentationTest {
    private static JsonObject json(String text) {
        return JsonParser.parseString(text).getAsJsonObject();
    }

    @Test void checksExactFieldsAndInclusiveNumericRangesWithoutAcceptingMissingFields() {
        var sample = json("""
            {"pose":"bite","elapsed_ticks":7.5,"keyframe_index":1,"layers":[],"animation":null}
            """);
        assertTrue(Testkit.matchesPresentation(sample, json("{\"pose\":\"bite\",\"layers\":[]}"),
            json("{\"elapsed_ticks\":[7.5,8]}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{\"pose\":\"idle\"}"), json("{}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{}"), json("{\"elapsed_ticks\":[0,7]}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{}"), json("{\"animation\":[0,1]}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{\"absent\":null}"), json("{}")));
        assertTrue(Testkit.matchesPresentation(sample, json("{\"animation\":null}"), json("{}")));
    }

    @Test void observesExactClientHealthAndMaximumIndependentlyOfRenderingFields() {
        var sample = json("{\"custom\":true,\"texture\":\"demo:textures/example.png\",\"layers\":[]}");
        EntityPresentationProbe.recordClientHealth(sample, 47.5f, 190f);
        assertTrue(Testkit.matchesPresentation(sample,
            json("{\"client_health\":47.5,\"client_max_health\":190,\"custom\":true,\"layers\":[]}"),
            json("{\"client_health\":[47.5,47.5]}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{\"client_health\":47}"), json("{}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{\"client_max_health\":100}"), json("{}")));
        assertFalse(Testkit.matchesPresentation(sample, json("{}"), json("{\"client_health\":[48,94]}")));
        assertEquals("demo:textures/example.png", sample.get("texture").getAsString());

        var vanilla = json("{\"custom\":false}");
        EntityPresentationProbe.recordClientHealth(vanilla, 94f, 100f);
        assertTrue(Testkit.matchesPresentation(vanilla,
            json("{\"client_health\":94,\"client_max_health\":100,\"custom\":false}"), json("{}")));
        // If authoritative server NBT has changed to 42 while the client still
        // holds 94, a check of the observed client state must fail, not infer 42.
        assertFalse(Testkit.matchesPresentation(vanilla, json("{\"client_health\":42}"), json("{}")));

        var dead = new JsonObject();
        EntityPresentationProbe.recordClientHealth(dead, 0f, 190f);
        assertTrue(Testkit.matchesPresentation(dead, json("{\"client_health\":0,\"client_max_health\":190}"),
            json("{}")));
        // An observation without the optional fields does not match numeric
        // expectations. Never manufacture zero for an absent health sample.
        var noHealth = json("{\"custom\":false}");
        assertFalse(Testkit.matchesPresentation(noHealth, json("{\"client_health\":0}"), json("{}")));
        assertFalse(Testkit.matchesPresentation(noHealth, json("{}"), json("{\"client_max_health\":[0,190]}")));
    }

    @Test void namedActorRequiresTheExactPreparedFrameNotEqualOrPriorState() {
        Object frame = new String("frame");
        Object stale = new String("frame");
        Object model = new Object();
        Object renderType = "fixture:translucent";
        var receipt = new EntityPresentationProbe.ActorSubmission(frame, model, renderType, 0x80ff8040);
        var result = json("{\"actor_model_prepared\":false,\"visible\":false}");
        assertEquals(frame, stale);
        assertNotSame(frame, stale);
        assertFalse(receipt.complete());
        assertEquals(EntityPresentationProbe.ActorSubmission.Match.UNRELATED,
                receipt.observe(result, stale, model, renderType, 0x80ff8040));
        assertFalse(receipt.complete());
        assertFalse(result.get("actor_model_prepared").getAsBoolean());
        assertFalse(Testkit.matchesPresentation(result,
                json("{\"actor_model_prepared\":true,\"actor_submitted_argb\":2164228160}"), json("{}")));

        assertEquals(EntityPresentationProbe.ActorSubmission.Match.MATCH,
                receipt.observe(result, frame, model, renderType, 0x80ff8040));
        assertTrue(receipt.complete());
        assertTrue(Testkit.matchesPresentation(result,
                json("""
                    {"actor_model_prepared":true,"visible":true,"actor_submitted_argb":2164228160,
                     "actor_submitted_render_type":"fixture:translucent","actor_model_matches":true,
                     "actor_render_type_matches":true,
                     "actor_color_matches":true}
                    """), json("{}")));

        var next = new EntityPresentationProbe.ActorSubmission(new Object(), model, renderType, 0x80ff8040);
        var nextResult = new JsonObject();
        assertEquals(EntityPresentationProbe.ActorSubmission.Match.UNRELATED,
                next.observe(nextResult, frame, model, renderType, 0x80ff8040));
        assertFalse(next.complete());
        assertFalse(nextResult.has("actor_model_prepared"));
    }

    @Test void actualNamedActorModelPassAndTintMustMatchTheSelectedSubmission() {
        Object frame = new Object();
        Object model = new Object();
        var receipt = new EntityPresentationProbe.ActorSubmission(frame, model, "fixture:translucent", 0x40abcdef);
        var wrongModel = new JsonObject();
        assertEquals(EntityPresentationProbe.ActorSubmission.Match.MISMATCH,
                receipt.observe(wrongModel, frame, new Object(), "fixture:translucent", 0x40abcdef));
        assertFalse(receipt.complete());
        assertFalse(wrongModel.get("actor_model_matches").getAsBoolean());
        assertFalse(wrongModel.get("visible").getAsBoolean());
        var wrongType = new JsonObject();
        assertEquals(EntityPresentationProbe.ActorSubmission.Match.MISMATCH,
                receipt.observe(wrongType, frame, model, "fixture:cutout", 0x40abcdef));
        assertFalse(receipt.complete());
        assertFalse(wrongType.get("actor_render_type_matches").getAsBoolean());
        assertTrue(wrongType.get("actor_color_matches").getAsBoolean());
        assertFalse(wrongType.get("visible").getAsBoolean());

        var wrongColor = new JsonObject();
        assertEquals(EntityPresentationProbe.ActorSubmission.Match.MISMATCH,
                receipt.observe(wrongColor, frame, model, "fixture:translucent", 0xffabcdef));
        assertFalse(receipt.complete());
        assertTrue(wrongColor.get("actor_render_type_matches").getAsBoolean());
        assertFalse(wrongColor.get("actor_color_matches").getAsBoolean());
        assertFalse(wrongColor.get("visible").getAsBoolean());
    }
}
