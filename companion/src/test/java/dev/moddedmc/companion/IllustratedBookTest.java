package dev.moddedmc.companion;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class IllustratedBookTest {
    private static final Identifier SCREEN = Identifier.parse("example:guide");

    private static JsonObject json(String source) {
        return JsonParser.parseString(source).getAsJsonObject();
    }

    private static JsonObject template() {
        return json("""
                {
                  "models":["example:head","example:section"],
                  "portraits":{},
                  "links":[
                    {"key":"subject","page":1,"x":218,"y":10,"size":28,
                     "buttonScale":1.2,"scale":1.1,"dx":0.5,"dy":-3,
                     "entity":"example:head","icon":"example:egg"}
                  ]
                }
                """);
    }

    private static JsonObject entry() {
        return json("""
                {
                  "key":"subject","title":"Sujet traduit","back":"example:guide/index/3",
                  "content":{
                    "version":1,"key":"subject","last":2,
                    "lines":[[0,10,22,""],[0,210,34,"  Texte traduit"],
                             [1,10,10,"Suite"],[2,210,10,"Fin"]],
                    "entities":[
                      {"page":0,"x":90,"y":80,"scale":1.05,
                       "entity":"example:head","pitch":30,"yaw":225,"roll":0,
                       "follow":true},
                      {"page":0,"x":115,"y":45,"scale":0.8,
                       "entity":"example:section","pitch":30,"yaw":140,"roll":0,
                       "follow":false,"variant":{"BodyModel":2}}
                    ],
                    "items":[],
                    "recipes":[{
                      "page":2,"x":210,"y":20,"scale":1.3,
                      "id":"example:craft","shapeless":false,
                      "cells":[{"item":"example:part"},null,
                               {"tag":"example:material",
                                "fallback":["example:one","example:two"]}],
                      "result":{"item":"example:crafted","count":6}
                    }]
                  }
                }
                """);
    }

    private static JsonObject index() {
        var state = entry();
        state.remove("back");
        state.addProperty("key", "root");
        state.addProperty("title", "Guide");
        var content = state.getAsJsonObject("content");
        content.addProperty("key", "root");
        content.add("entities", new JsonArray());
        content.add("recipes", new JsonArray());
        content.getAsJsonArray("items").add(json("""
                {"page":0,"x":25,"y":14,"scale":2.75,"item":"example:icon","period":40,
                 "cycle":[{"entity":"example:head","scale":0.6},
                          {"entity":"example:section","scale":1.2}]}
                """));
        state.add("links", json("""
                {"subject":{"title":"Sujet traduit","action":"example:guide/entry/subject"}}
                """));
        return state;
    }

    private static IllustratedBook read(JsonObject state) {
        return IllustratedBook.read(SCREEN, template(), state);
    }

    @Test void localizedLinesArePreservedWithoutRewrapping() {
        var book = read(entry());
        assertNotNull(book);
        assertEquals("Sujet traduit", book.title());
        assertFalse(book.index());
        assertEquals(2, book.last());
        assertEquals(new IllustratedBook.Line(0, 210, 34, "  Texte traduit"),
                book.lines().get(1));
        assertEquals("", book.lines().getFirst().text());
        assertEquals(0, book.initialSpread(2));
        assertEquals("example:guide/index/3", book.back());
        assertEquals(2, book.entities().size());
        assertTrue(book.entities().getFirst().follow());
        assertEquals(2, book.entities().getLast().bodyModel());
        var recipe = book.recipes().getFirst();
        assertEquals(2, recipe.at().page());
        assertEquals(6, recipe.count());
        assertTrue(recipe.cells().get(1).choices().isEmpty());
        assertEquals(2, recipe.cells().getLast().choices().size());
        assertEquals("example:material", recipe.cells().getLast().tag().toString());
    }

    @Test void indexUsesServerActionsAndRestoresTheSpread() {
        var book = read(index());
        assertNotNull(book);
        assertTrue(book.index());
        assertEquals(1, book.initialSpread(1));
        assertEquals(2, book.initialSpread(32));
        assertEquals(0, book.initialSpread(-1));
        assertEquals("example:guide/entry/subject", book.targets().get("subject").action());
        var link = book.links().get("subject");
        assertEquals(.5f, link.dx());
        assertEquals(1.2f, link.buttonScale());
        assertEquals(28, link.size());
        assertEquals(2, book.models().size());
        assertEquals(40, book.items().getFirst().period());
        assertEquals(2, book.items().getFirst().cycle().size());
    }

    @Test void laterArtworkSurvivesShortTranslations() {
        var state = entry();
        state.getAsJsonObject("content").add("lines", new JsonArray());
        var book = read(state);
        assertNotNull(book);
        assertEquals(2, book.last());
        assertEquals(2, book.recipes().getFirst().at().page());
    }

    @Test void defaultPoseCanOnlySelectAnExistingModel() {
        var data = template();
        var defaults = json("""
                {"example:head":[{"part":"root","variant":"adult","scale":0.9},
                                  {"part":"neck","variant":"green","scale":1.01}]}
                """);
        data.add("default_poses", defaults);
        var book = IllustratedBook.read(SCREEN, data, entry());
        assertNotNull(book);
        assertEquals(new IllustratedBook.Pose("root", "adult", 0.9f),
                book.defaultPoses().get(new IllustratedBook.Preview(Identifier.parse("example:head"), 0)));
        assertEquals(new IllustratedBook.Pose("neck", "green", 1.01f),
                book.defaultPoses().get(new IllustratedBook.Preview(Identifier.parse("example:head"), 1)));
        defaults.add("example:other", defaults.get("example:head"));
        assertNull(IllustratedBook.read(SCREEN, data, entry()));
        defaults.remove("example:other");
        defaults.getAsJsonArray("example:head").get(1).getAsJsonObject().addProperty("scale", 0);
        assertNull(IllustratedBook.read(SCREEN, data, entry()));
    }

    @Test void inventoryIsNamespacedBoundedAndIndependentOfLinkCount() {
        var book = template();
        var models = new JsonArray();
        for (int i = 0; i < 98; i++) models.add("example:rig_" + i);
        book.add("models", models);
        assertEquals(98, IllustratedBook.read(SCREEN, book, entry()).models().size());
        models.add("outside:rig");
        assertNull(IllustratedBook.read(SCREEN, book, entry()));
        models.remove(models.size() - 1);
        models.add("example:rig_0");
        assertNull(IllustratedBook.read(SCREEN, book, entry()));
        models.remove(models.size() - 1);
        for (int i = 98; i < 257; i++) models.add("example:rig_" + i);
        assertFalse(IllustratedBook.validTemplate(book));
    }

    @Test void ordinaryAndDirectOnlyEntriesDoNotNeedAnIndexLink() {
        var state = entry();
        state.addProperty("key", "unlisted");
        state.getAsJsonObject("content").addProperty("key", "unlisted");
        var book = read(state);
        assertNotNull(book);
        assertFalse(book.links().containsKey("unlisted"));
        assertEquals("example:guide/index/3", book.back());
    }

    @Test void titleAndCycleMathUseTheOriginalBoundaries() {
        assertEquals(2f, IllustratedBook.titleScale(80));
        assertEquals(1.78f, IllustratedBook.titleScale(100), .0001f);
        assertEquals(.05f, IllustratedBook.titleScale(1000), .0001f);
        assertEquals(0, IllustratedBook.cycleIndex(39, 40, 2));
        assertEquals(1, IllustratedBook.cycleIndex(40, 40, 2));
        assertEquals(0, IllustratedBook.cycleIndex(80, 40, 2));
        assertEquals(1, IllustratedBook.cycleIndex(20, 20, 2));
    }

    @Test void rejectsWrongTypesUnsafeIdentifiersAndExcessGeometry() {
        for (var field : new String[]{"version", "last"}) {
            var state = entry();
            state.getAsJsonObject("content").addProperty(field, "1");
            assertNull(read(state));
        }
        var state = entry();
        state.getAsJsonObject("content").addProperty("key", "different");
        assertNull(read(state));
        state = entry();
        state.getAsJsonObject("content").getAsJsonArray("lines")
                .get(0).getAsJsonArray().set(3, new com.google.gson.JsonPrimitive(1));
        assertNull(read(state));
        state = entry();
        state.getAsJsonObject("content").getAsJsonArray("entities")
                .get(0).getAsJsonObject().addProperty("scale", Double.POSITIVE_INFINITY);
        assertNull(read(state));
        state = entry();
        state.getAsJsonObject("content").getAsJsonArray("entities")
                .get(1).getAsJsonObject().getAsJsonObject("variant").addProperty("Other", 1);
        assertNull(read(state));
        state = entry();
        state.getAsJsonObject("content").getAsJsonArray("recipes")
                .get(0).getAsJsonObject().addProperty("page", 3);
        assertNull(read(state));
        state = entry();
        state.addProperty("back", "example:guide/../unsafe");
        assertNull(read(state));
        state = index();
        state.addProperty("back", "example:guide/index/0");
        assertNull(read(state));
        state = index();
        state.getAsJsonObject("links").add("unexpected",
                json("{\"title\":\"X\",\"action\":\"example:unknown\"}"));
        assertNull(read(state));
    }

    @Test void rejectsMalformedLinkAndCycle() {
        var book = template();
        var link = book.getAsJsonArray("links").get(0).getAsJsonObject();
        link.addProperty("x", 389);
        assertFalse(IllustratedBook.validTemplate(book));
        book = template();
        book.getAsJsonArray("links").add(book.getAsJsonArray("links").get(0).deepCopy());
        assertFalse(IllustratedBook.validTemplate(book));
        var state = index();
        state.getAsJsonObject("content").getAsJsonArray("items").get(0)
                .getAsJsonObject().addProperty("period", 0);
        assertNull(read(state));
        state = entry();
        state.getAsJsonObject("content").getAsJsonArray("recipes").get(0)
                .getAsJsonObject().getAsJsonObject("result").addProperty("count", 100);
        assertNull(read(state));
    }

    @Test void validatesTheCompleteStandaloneCatalog() {
        var screen = json("""
                {"version":2,"title":"Example","width":390,"height":194,
                 "color":6318886,"tabs":[],"lists":[],"labels":[],"layers":[],"controls":[],
                 "atlases":{
                   "book_binding":{"texture":"textures/gui/book/binding.png","width":512,"height":512},
                   "book_pages":{"texture":"textures/gui/book/pages.png","width":512,"height":512},
                   "widgets":{"texture":"textures/gui/book/widgets.png","width":256,"height":256}
                 }}
                """);
        screen.add("book", template());
        var catalog = new JsonObject();
        catalog.add("guide", screen);
        assertNotNull(StandaloneLayout.parse(catalog.toString(), "guide"));
        screen.getAsJsonObject("atlases").remove("book_pages");
        assertNull(StandaloneLayout.parse(catalog.toString(), "guide"));
    }
}
