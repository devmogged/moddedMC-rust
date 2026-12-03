package dev.moddedmc.testkit;

import com.google.gson.*;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.concurrent.CompletableFuture;

/** Bounded JSONL codec shared by the loopback transport and its unit tests. */
public final class Wire {
    public static final int MAX_LINE = 1 << 20;
    public static final Gson GSON = new GsonBuilder().serializeNulls().create();
    public record Request(String id, String command, JsonObject args, int timeoutMs,
                   long deadline, CompletableFuture<JsonObject> reply) {}

    public static JsonObject object(Object... pairs) {
        JsonObject object = new JsonObject();
        for (int i = 0; i < pairs.length; i += 2)
            object.add((String)pairs[i], GSON.toJsonTree(pairs[i + 1]));
        return object;
    }

    public static JsonObject read(InputStream input) throws IOException {
        ByteArrayOutputStream line = new ByteArrayOutputStream();
        for (int c; (c = input.read()) != -1;) {
            if (c == '\n') {
                String decoded = StandardCharsets.UTF_8.newDecoder()
                    .decode(ByteBuffer.wrap(line.toByteArray())).toString();
                return JsonParser.parseString(decoded).getAsJsonObject();
            }
            if (line.size() >= MAX_LINE) throw new IOException("JSONL limit");
            line.write(c);
        }
        if (line.size() != 0) throw new EOFException("Incomplete JSONL");
        return null;
    }

    public static void write(OutputStream output, JsonObject value) throws IOException {
        byte[] line = (GSON.toJson(value) + "\n").getBytes(StandardCharsets.UTF_8);
        if (line.length > MAX_LINE) throw new IOException("JSONL reply limit");
        output.write(line);
        output.flush();
    }

    public static String string(JsonObject args, String key) {
        JsonElement value = args.get(key);
        if (value == null || !value.isJsonPrimitive() ||
                !value.getAsJsonPrimitive().isString())
            throw new IllegalArgumentException("Expected string: " + key);
        return value.getAsString();
    }

    public static int integer(JsonObject args, String key, int min, int max) {
        JsonElement value = args.get(key);
        if (value == null || !value.isJsonPrimitive() ||
                !value.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("Expected integer: " + key);
        int n;
        try { n = value.getAsBigDecimal().intValueExact(); }
        catch (ArithmeticException e) { throw new IllegalArgumentException("Expected integer: " + key); }
        if (n < min || n > max) throw new IllegalArgumentException("Out of range: " + key);
        return n;
    }

    public static Request parse(JsonObject json) {
        String id = string(json, "id");
        if (id.isEmpty() || id.length() > 128) throw new IllegalArgumentException("Invalid id");
        String command = string(json, "command");
        if (command.isEmpty() || command.length() > 128) throw new IllegalArgumentException("Invalid command");
        JsonObject args = json.has("args") ? json.getAsJsonObject("args") : new JsonObject();
        int ms = json.has("timeout_ms") ? integer(json, "timeout_ms", 1, 300000) : 10000;
        return new Request(id, command, args, ms,
            System.nanoTime() + ms * 1_000_000L, new CompletableFuture<>());
    }

    public static boolean authentic(String expected, String received) {
        return MessageDigest.isEqual(expected.getBytes(StandardCharsets.UTF_8),
            received.getBytes(StandardCharsets.UTF_8));
    }

    public static JsonObject pass(String id, JsonObject result) {
        return object("id", id, "status", "PASS", "result", result);
    }

    public static JsonObject error(String id, String status, String code, String message) {
        return object("id", id, "status", status, "result", new JsonObject(),
            "error", object("code", code, "message", message));
    }
}
