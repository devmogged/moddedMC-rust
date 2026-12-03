package dev.moddedmc.testkit;

import com.google.gson.*;
import java.io.*;
import java.net.*;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.*;

/** One authenticated controller. Only the gametest thread consumes commands. */
public final class Transport implements AutoCloseable {
    private final ServerSocket listener;
    private final String token;
    private final List<String> capabilities;
    private final String minecraft, adapter;
    private volatile Socket active;
    private volatile boolean closed;
    private final BlockingQueue<Wire.Request> requests = new ArrayBlockingQueue<>(1);

    public Transport(int port, String token, String minecraft, String adapter, List<String> capabilities) throws IOException {
        this.token = token;
        this.minecraft = minecraft;
        this.adapter = adapter;
        this.capabilities = List.copyOf(capabilities);
        listener = new ServerSocket();
        listener.bind(new InetSocketAddress(InetAddress.getByAddress(new byte[]{127, 0, 0, 1}), port), 1);
    }

    public void start(Path directory, String username) throws IOException {
        Path ready = directory.resolve("ready.json");
        Path temporary = directory.resolve("ready.tmp");
        Files.writeString(temporary, Wire.GSON.toJson(Wire.object("protocol", 1,
            "host", "127.0.0.1", "port", listener.getLocalPort(),
            "pid", ProcessHandle.current().pid(), "username", username)),
            StandardOpenOption.CREATE_NEW);
        Files.move(temporary, ready, StandardCopyOption.ATOMIC_MOVE);
        Thread.ofPlatform().daemon().name("testkit-loopback").start(this::accept);
    }

    public Wire.Request poll() { return requests.poll(); }

    private void accept() {
        while (!closed) {
            try (Socket socket = listener.accept()) {
                active = socket;
                socket.setSoTimeout(10000);
                socket.setTcpNoDelay(true);
                serve(socket);
            } catch (IOException | RuntimeException e) {
                // Never log raw input or authentication material.
            } finally { active = null; }
        }
    }

    private void serve(Socket socket) throws IOException {
        InputStream input = new BufferedInputStream(socket.getInputStream());
        OutputStream output = new BufferedOutputStream(socket.getOutputStream());
        JsonObject hello = Wire.read(input);
        if (hello == null) return;
        Wire.Request first = Wire.parse(hello);
        if (!first.command().equals("hello") ||
                !first.args().has("token") ||
                !Wire.authentic(token, Wire.string(first.args(), "token"))) {
            Wire.write(output, Wire.error(first.id(), "FAIL", "AUTH", "Authentication required"));
            return;
        }
        if (Wire.integer(first.args(), "protocol", 1, Integer.MAX_VALUE) != 1) {
            Wire.write(output, Wire.error(first.id(), "FAIL", "VERSION", "Expected protocol 1"));
            return;
        }
        Wire.write(output, Wire.pass(first.id(), Wire.object("protocol", 1,
            "minecraft", minecraft, "adapter", adapter, "capabilities", capabilities)));
        socket.setSoTimeout(0);
        Set<String> ids = new HashSet<>();
        ids.add(first.id());
        while (!closed) {
            JsonObject json = Wire.read(input);
            if (json == null) return;
            Wire.Request request;
            try { request = Wire.parse(json); }
            catch (RuntimeException e) {
                String id = Wire.string(json, "id");
                if (id.isEmpty() || id.length() > 128) return;
                Wire.write(output, Wire.error(id, "FAIL", "BAD_REQUEST", "Invalid request"));
                continue;
            }
            if (!ids.add(request.id()) || request.command().equals("hello")) {
                Wire.write(output, Wire.error(request.id(), "FAIL", "BAD_REQUEST", "Duplicate request or hello"));
                continue;
            }
            if (ids.size() > 100000) return;
            if (!capabilities.contains(request.command())) {
                Wire.write(output, Wire.error(request.id(), "BLOCKED", "UNSUPPORTED", "Unavailable command"));
                continue;
            }
            try {
                if (!requests.offer(request)) throw new IllegalStateException("Outstanding command");
                // A controller must wait for the reply before sending another line.
                // Detect EOF while the game thread owns input, rather than allowing
                // a disconnected controller's command to keep running.
                socket.setSoTimeout(10);
                try {
                    while (!request.reply().isDone()) {
                        if (System.nanoTime() - request.deadline() >= 1_000_000_000L)
                            throw new TimeoutException();
                        try {
                            input.read(); // EOF or pipelined input both terminate this run.
                            request.reply().cancel(false);
                            closed = true;
                            return;
                        } catch (SocketTimeoutException ignored) {
                            // The game thread may complete the request at any tick.
                        } catch (IOException e) {
                            request.reply().cancel(false);
                            closed = true;
                            return;
                        }
                    }
                } finally { socket.setSoTimeout(0); }
                JsonObject reply = request.reply().get();
                Wire.write(output, reply);
                if (request.command().equals("shutdown") && reply.get("status").getAsString().equals("PASS")) {
                    closed = true;
                    return;
                }
            } catch (TimeoutException e) {
                // A stuck client-thread task cannot safely be canceled. End only this owned JVM.
                try { Wire.write(output, Wire.error(request.id(), "FAIL", "TIMEOUT", "Client stalled; ending run")); }
                finally { Runtime.getRuntime().halt(2); }
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                return;
            } catch (ExecutionException e) {
                return;
            }
        }
    }

    public boolean isClosed() { return closed; }

    @Override public void close() throws IOException {
        closed = true;
        listener.close();
        Socket socket = active;
        if (socket != null) socket.close();
    }
}
