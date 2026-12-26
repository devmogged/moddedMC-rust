package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import org.junit.jupiter.api.Test;
import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.List;
import org.junit.jupiter.api.io.TempDir;
import static org.junit.jupiter.api.Assertions.*;

class WireTest {
    @TempDir Path directory;

    @Test void requestBoundsAndUtf8() throws Exception {
        var json = Wire.object("id", "日本語", "command", "ping", "args", new JsonObject(), "timeout_ms", 42);
        var output = new ByteArrayOutputStream();
        Wire.write(output, json);
        assertEquals(json, Wire.read(new ByteArrayInputStream(output.toByteArray())));
        output.reset();
        Wire.write(output, Wire.object("screen", null));
        assertTrue(Wire.read(new ByteArrayInputStream(output.toByteArray())).get("screen").isJsonNull());
        var parsed = Wire.parse(json);
        assertEquals(42, parsed.timeoutMs());
        assertEquals("日本語", parsed.id());
        json.addProperty("timeout_ms", 0);
        assertThrows(IllegalArgumentException.class, () -> Wire.parse(json));
        json.addProperty("timeout_ms", 1.5);
        assertThrows(IllegalArgumentException.class, () -> Wire.parse(json));
        assertThrows(EOFException.class, () -> Wire.read(new ByteArrayInputStream("{".getBytes(StandardCharsets.UTF_8))));
        assertThrows(IOException.class, () -> Wire.read(new ByteArrayInputStream(new byte[Wire.MAX_LINE + 1])));
        assertThrows(IOException.class, () -> Wire.read(new ByteArrayInputStream(new byte[]{(byte)0xff, '\n'})));
    }

    @Test void dragPathPreflightsAllBoundedPoints() {
        var json = com.google.gson.JsonParser.parseString("[[-50,-49],[49.5,50]]");
        assertEquals(List.of(new Wire.ScreenPoint(0, 1), new Wire.ScreenPoint(99.5, 100)),
            Wire.dragPath(json, 100, 101));
        assertEquals(8, Wire.dragPath(com.google.gson.JsonParser.parseString(
            "[[0,0],[1,1],[2,2],[3,3],[4,4],[5,5],[6,6],[7,7]]"), 100, 101).size());
        for (String invalid : List.of("null", "{}", "[]", "[[0,0]]", "[[0,0],[50,0]]",
                "[[0,0],[0,51]]", "[[0,0],[-51,0]]", "[[0,0],[0,-51]]", "[[0,0],[1]]",
                "[[0,0],[\"1\",2]]", "[[0,0],[null,0]]", "[[0,0],[1e999,0]]",
                "[[0,0],[1,1],[2,2],[3,3],[4,4],[5,5],[6,6],[7,7],[8,8]]")) {
            assertThrows(IllegalArgumentException.class,
                () -> Wire.dragPath(com.google.gson.JsonParser.parseString(invalid), 100, 101), invalid);
        }
        assertThrows(IllegalArgumentException.class, () -> Wire.dragPath(json, 0, 101));
    }

    @Test void authenticationAndCommandDispatch() throws Exception {
        String token = "a".repeat(64);
        try (var transport = new Transport(0, token, "1.21.1", "test-adapter", List.of("hello", "ping", "shutdown"))) {
            transport.start(directory, "TestClient");
            var ready = com.google.gson.JsonParser.parseString(java.nio.file.Files.readString(directory.resolve("ready.json"))).getAsJsonObject();
            assertEquals("127.0.0.1", ready.get("host").getAsString());
            assertEquals(ProcessHandle.current().pid(), ready.get("pid").getAsLong());
            int port = ready.get("port").getAsInt();
            try (var rejected = new Socket("127.0.0.1", port)) {
                rejected.setSoTimeout(2000);
                Wire.write(rejected.getOutputStream(), Wire.object("id", "bad", "command", "hello",
                    "args", Wire.object("protocol", 1, "token", "wrong")));
                assertEquals("AUTH", Wire.read(rejected.getInputStream()).getAsJsonObject("error").get("code").getAsString());
                assertNull(Wire.read(rejected.getInputStream()));
            }
            try (var socket = new Socket("127.0.0.1", port)) {
                socket.setSoTimeout(2000);
                Wire.write(socket.getOutputStream(), Wire.object("id", "hello", "command", "hello",
                    "args", Wire.object("protocol", 1, "token", token)));
                var hello = Wire.read(socket.getInputStream()).getAsJsonObject("result");
                assertEquals("test-adapter", hello.get("adapter").getAsString());
                assertEquals("1.21.1", hello.get("minecraft").getAsString());
                Wire.write(socket.getOutputStream(), Wire.object("id", "missing", "command", "unknown"));
                assertEquals("BLOCKED", Wire.read(socket.getInputStream()).get("status").getAsString());
                Wire.write(socket.getOutputStream(), Wire.object("id", "ping", "command", "ping"));
                Wire.Request request = null;
                long until = System.nanoTime() + 2_000_000_000L;
                while (request == null && System.nanoTime() < until) {
                    request = transport.poll();
                    if (request == null) Thread.sleep(5);
                }
                assertNotNull(request);
                assertEquals("ping", request.command());
                request.reply().complete(Wire.pass(request.id(), Wire.object("connected", false)));
                assertFalse(Wire.read(socket.getInputStream()).getAsJsonObject("result").get("connected").getAsBoolean());
                Wire.write(socket.getOutputStream(), Wire.object("id", "ping", "command", "ping"));
                assertEquals("BAD_REQUEST", Wire.read(socket.getInputStream()).getAsJsonObject("error").get("code").getAsString());
            }
        }
    }

    @Test void controllerDisconnectCancelsOutstandingCommand() throws Exception {
        String token = "b".repeat(64);
        try (var transport = new Transport(0, token, "26.3", "test", List.of("hello", "move"))) {
            transport.start(directory, "TestClient");
            var ready = com.google.gson.JsonParser.parseString(java.nio.file.Files.readString(directory.resolve("ready.json"))).getAsJsonObject();
            Wire.Request request = null;
            try (var socket = new Socket("127.0.0.1", ready.get("port").getAsInt())) {
                socket.setSoTimeout(2000);
                Wire.write(socket.getOutputStream(), Wire.object("id", "hello", "command", "hello",
                    "args", Wire.object("protocol", 1, "token", token)));
                assertEquals("PASS", Wire.read(socket.getInputStream()).get("status").getAsString());
                Wire.write(socket.getOutputStream(), Wire.object("id", "move", "command", "move", "timeout_ms", 30000));
                long until = System.nanoTime() + 2_000_000_000L;
                while (request == null && System.nanoTime() < until) {
                    request = transport.poll();
                    if (request == null) Thread.sleep(5);
                }
                assertNotNull(request);
            }
            long until = System.nanoTime() + 2_000_000_000L;
            while (!transport.isClosed() && System.nanoTime() < until) Thread.sleep(5);
            assertTrue(transport.isClosed());
            assertTrue(request.reply().isCancelled());
        }
    }
}
