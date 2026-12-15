// Bounded, read-only NBT inspection for port_structures.py. No mod classes on the classpath.
import java.io.*;
import java.util.TreeSet;
import java.util.zip.GZIPInputStream;

class ReadStructureRefs {
    static final int MAX_FILE = 8 << 20;
    static final int MAX_NBT = 64 << 20;
    static final int MAX_REFS = 8192;
    static final int MAX_OUTPUT = 32 << 20;

    enum Part { ROOT, BLOCK, BLOCK_DATA, ENTITY, ENTITY_DATA, PALETTES, PALETTE, OTHER }

    final TreeSet<String> refs = new TreeSet<>();
    final DataInputStream in;
    boolean palette, blocks, size;
    int paletteLimit = Integer.MAX_VALUE, maxState = -1;

    ReadStructureRefs(byte[] data) {
        in = new DataInputStream(new ByteArrayInputStream(data));
    }

    static byte[] unpack(byte[] raw) throws IOException {
        if (raw.length < 2 || raw[0] != 31 || raw[1] != -117) return raw;
        try (var gzip = new GZIPInputStream(new ByteArrayInputStream(raw))) {
            var data = gzip.readNBytes(MAX_NBT + 1);
            if (data.length > MAX_NBT) throw new IOException();
            return data;
        }
    }

    int count() throws IOException {
        int count = in.readInt();
        if (count < 0 || count > in.available()) throw new IOException();
        return count;
    }

    void ref(String kind, String key) throws IOException {
        if (key.length() > 256 || !key.matches("[a-z0-9_./:-]+")) throw new IOException();
        refs.add(kind + " " + key);
        if (refs.size() > MAX_REFS) throw new IOException();
    }

    void value(int type, int depth, Part part) throws IOException {
        if (depth > 64) throw new IOException();
        switch (type) {
            case 1 -> in.readByte();
            case 2 -> in.readShort();
            case 3, 5 -> in.readInt();
            case 4, 6 -> in.readLong();
            case 7 -> in.skipNBytes(count());
            case 8 -> in.skipNBytes(in.readUnsignedShort());
            case 9 -> {
                int child = in.readUnsignedByte();
                int length = count();
                if (child > 12 || (length > 0 && child == 0)) throw new IOException();
                if (part == Part.PALETTES && (child != 9 || length == 0)) throw new IOException();
                if ((part == Part.PALETTE || part == Part.BLOCK || part == Part.ENTITY)
                        && length != 0 && child != 10) throw new IOException();
                if (part == Part.PALETTE) paletteLimit = Math.min(paletteLimit, length);
                Part entry = part == Part.PALETTES ? Part.PALETTE : part;
                for (int i = 0; i < length; i++) value(child, depth + 1, entry);
            }
            case 10 -> compound(depth, part);
            case 11 -> in.skipNBytes(4L * count());
            case 12 -> in.skipNBytes(8L * count());
            default -> throw new IOException();
        }
    }

    void compound(int depth, Part part) throws IOException {
        String id = null, pool = null;
        boolean pos = false, state = false;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (part == Part.ROOT && key.equals("size")) {
                if (size || type != 9 || in.readByte() != 3 || count() != 3) throw new IOException();
                int x = in.readInt(), y = in.readInt(), z = in.readInt();
                if (x <= 0 || y <= 0 || z <= 0) throw new IOException();
                refs.add("size " + x + " " + y + " " + z);
                size = true;
            } else if (part == Part.ROOT && (key.equals("palette") || key.equals("palettes"))) {
                if (palette || type != 9) throw new IOException();
                palette = true;
                value(type, depth + 1, key.equals("palettes") ? Part.PALETTES : Part.PALETTE);
            } else if (part == Part.ROOT && key.equals("blocks")) {
                if (blocks || type != 9) throw new IOException();
                blocks = true;
                value(type, depth + 1, Part.BLOCK);
            } else if (part == Part.ROOT && key.equals("entities")) {
                if (type != 9) throw new IOException();
                value(type, depth + 1, Part.ENTITY);
            } else if (part == Part.BLOCK && key.equals("pos")) {
                if (pos || type != 9 || in.readByte() != 3 || count() != 3) throw new IOException();
                in.skipNBytes(12);
                pos = true;
            } else if (part == Part.BLOCK && key.equals("state")) {
                if (state || type != 3) throw new IOException();
                int index = in.readInt();
                if (index < 0) throw new IOException();
                maxState = Math.max(maxState, index);
                state = true;
            } else if ((part == Part.BLOCK || part == Part.ENTITY) && key.equals("nbt")) {
                if (type != 10) throw new IOException();
                value(type, depth + 1, part == Part.BLOCK ? Part.BLOCK_DATA : Part.ENTITY_DATA);
            } else if (part == Part.PALETTE && (key.equals("Name") || key.equals("id") || key.isEmpty())) {
                if (id != null || type != 8) throw new IOException();
                id = in.readUTF();
            } else if ((part == Part.BLOCK_DATA || part == Part.ENTITY_DATA) && key.equals("id")) {
                if (id != null || type != 8) throw new IOException();
                id = in.readUTF();
            } else if (part == Part.BLOCK_DATA && key.equals("pool")) {
                if (pool != null || type != 8) throw new IOException();
                pool = in.readUTF();
            } else if ((part == Part.BLOCK_DATA || part == Part.ENTITY_DATA) && key.equals("LootTable")) {
                if (type != 8) throw new IOException();
                ref("loot", in.readUTF());
            } else {
                value(type, depth + 1, Part.OTHER);
            }
        }
        if (part == Part.BLOCK && (!pos || !state)) throw new IOException();
        if (part == Part.PALETTE) {
            if (id == null) throw new IOException();
            ref("block", id);
        }
        if (part == Part.BLOCK_DATA && pool != null) ref("pool", pool);
        if (part == Part.ENTITY_DATA && id != null) ref("entity", id);
    }

    void read() throws IOException {
        if (in.readUnsignedByte() != 10) throw new IOException();
        in.readUTF();
        value(10, 0, Part.ROOT);
        if (in.available() != 0 || !size || !blocks || !palette || maxState >= paletteLimit) throw new IOException();
    }

    public static void main(String[] args) throws IOException {
        var stream = new DataInputStream(new BufferedInputStream(System.in));
        long budget = 1L << 30;
        int output = MAX_OUTPUT;
        for (int length; (length = stream.readInt()) != 0;) {
            if (length < 0 || length > MAX_FILE) throw new IOException("Oversized template");
            var raw = new byte[length];
            stream.readFully(raw);
            try {
                if (budget <= 0 || output <= 0) throw new IOException();
                var data = unpack(raw);
                budget -= data.length;
                if (budget < 0) throw new IOException();
                var reader = new ReadStructureRefs(data);
                reader.read();
                for (String ref : reader.refs) output -= ref.length() + 2;
                if (output < 0) throw new IOException();
                for (String ref : reader.refs) System.out.println(ref);
            } catch (IOException e) {
                System.out.println("review invalid or oversized structure NBT");
            }
            System.out.println("=");
        }
    }
}
