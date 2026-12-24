package dev.moddedmc.companion;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.nio.file.FileAlreadyExistsException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.List;
import java.util.Locale;
import net.minecraft.client.Minecraft;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Vec3i;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtIo;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.levelgen.structure.templatesystem.StructureTemplate;

/** A Quill file is created only by a local button press, in this game instance's schematics directory. */
final class SchematicFiles {
    static final Identifier QUILL_SCREEN = Identifier.parse("create:schematic_quill");
    static final Identifier TABLE_SCREEN = Identifier.parse("create:schematic_table_files");
    private static final Identifier QUILL = Identifier.parse("create:schematic_and_quill");
    private static final int MAX_CELLS = 65_536;
    private static final int MAX_SIDE = 151;
    static final int MAX_FILE = 256 * 1024;

    record SavedQuill(String name, int bytes) {}

    static SavedQuill saveQuill(Minecraft client, JsonArray bounds, String name) {
        var level = client.level;
        var player = client.player;
        if (level == null || player == null || !Companion.negotiated() || bounds == null || bounds.size() != 6
                || name.length() > 64 || name.codePoints().anyMatch(Character::isISOControl)
                || !QUILL.equals(player.getMainHandItem().get(DataComponents.ITEM_MODEL))) return null;
        try {
            var min = block(bounds, 0);
            var max = block(bounds, 3);
            if (min.distSqr(player.blockPosition()) > 151L * 151 || max.distSqr(player.blockPosition()) > 151L * 151
                    || level.isOutsideBuildHeight(min) || level.isOutsideBuildHeight(max)) return null;
            int width = Math.subtractExact(max.getX(), min.getX()) + 1;
            int height = Math.subtractExact(max.getY(), min.getY()) + 1;
            int depth = Math.subtractExact(max.getZ(), min.getZ()) + 1;
            if (width <= 0 || height <= 0 || depth <= 0 || width > MAX_SIDE || height > MAX_SIDE
                    || depth > MAX_SIDE || (long) width * height * depth > MAX_CELLS) return null;
            for (int x = min.getX() >> 4; x <= max.getX() >> 4; x++) {
                for (int z = min.getZ() >> 4; z <= max.getZ() >> 4; z++) {
                    if (!level.hasChunk(x, z)) return null;
                }
            }
            var structure = new StructureTemplate();
            // Create exports the player's ordinary local palette, rather than synthesizing one from server replies.
            structure.fillFromWorld(level, min, new Vec3i(width, height, depth), true, List.of(Blocks.AIR));
            var exported = structure.save(new CompoundTag());
            for (var entry : exported.getListOrEmpty("palette")) {
                if (entry instanceof CompoundTag tag && "minecraft:structure_void".equals(tag.getStringOr("Name", ""))) {
                    tag.putString("Name", "minecraft:air");
                    tag.remove("Properties");
                }
            }
            var bytes = new ByteArrayOutputStream();
            NbtIo.writeCompressed(exported, bytes);
            String file = writeNewFile(client.gameDirectory.toPath().resolve("schematics"), name, bytes.toByteArray());
            return file == null ? null : new SavedQuill(file, bytes.size());
        } catch (IOException | RuntimeException ignored) {
            return null;
        }
    }

    private static BlockPos block(JsonArray values, int offset) {
        return new BlockPos(coordinate(values, offset), coordinate(values, offset + 1), coordinate(values, offset + 2));
    }

    private static int coordinate(JsonArray values, int offset) {
        int value = values.get(offset).getAsBigDecimal().intValueExact();
        if (Math.abs((long) value) > 30_000_000) throw new IllegalArgumentException("Invalid schematic coordinate");
        return value;
    }

    private static boolean fileName(String name) {
        return !name.startsWith(".") && name.length() <= 100 && name.matches("(?i)[A-Za-z0-9_. -]+\\.nbt");
    }

    static JsonArray localFiles(Minecraft client, int max) {
        var result = new JsonArray();
        var dir = client.gameDirectory.toPath().resolve("schematics");
        if (!Files.isDirectory(dir, LinkOption.NOFOLLOW_LINKS) || max < 1 || max > MAX_FILE) return result;
        try (var entries = Files.list(dir)) {
            var found = entries.filter(path -> fileName(path.getFileName().toString())
                            && Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS))
                    .limit(1024).map(Path::getFileName).map(Path::toString).sorted().toList();
            for (String name : found) {
                if (Files.size(dir.resolve(name)) > max) continue;
                var row = new JsonObject();
                row.addProperty("label", name);
                row.addProperty("action", "choose_local_file");
                row.addProperty("file", name);
                result.add(row);
            }
        } catch (IOException ignored) {}
        return result;
    }

    static byte[] readSelected(Minecraft client, String name, int max) {
        if (!fileName(name) || max < 1 || max > MAX_FILE) return null;
        var dir = client.gameDirectory.toPath().resolve("schematics");
        if (!Files.isDirectory(dir, LinkOption.NOFOLLOW_LINKS)) return null;
        var path = dir.resolve(name);
        if (!Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) return null;
        try (var input = Files.newInputStream(path, LinkOption.NOFOLLOW_LINKS)) {
            byte[] bytes = input.readNBytes(max + 1);
            return bytes.length == 0 || bytes.length > max ? null : bytes;
        } catch (IOException ignored) {
            return null;
        }
    }

    private static String writeNewFile(Path directory, String name, byte[] bytes) throws IOException {
        String stem = (name.isBlank() ? "My Schematic" : name).toLowerCase(Locale.ROOT).replaceAll("\\W+", "_");
        if (stem.matches("con|prn|aux|nul|com[1-9]|lpt[1-9]")) stem = "_" + stem;
        Files.createDirectories(directory);
        if (!Files.isDirectory(directory, LinkOption.NOFOLLOW_LINKS)) return null;
        for (int i = 0; i < 10_000; i++) {
            String file = stem + (i == 0 ? "" : "_" + i) + ".nbt";
            var path = directory.resolve(file);
            boolean created = false;
            try (var output = Files.newOutputStream(path, StandardOpenOption.WRITE,
                    StandardOpenOption.CREATE_NEW, LinkOption.NOFOLLOW_LINKS)) {
                created = true;
                output.write(bytes);
                return file;
            } catch (FileAlreadyExistsException ignored) {
                // Keep the earlier save and choose the next released suffix.
            } catch (IOException e) {
                if (created) Files.deleteIfExists(path);
                throw e;
            }
        }
        return null;
    }
}
