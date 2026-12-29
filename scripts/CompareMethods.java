// Compare class files as data. No release classes are linked or loaded.
import java.io.BufferedInputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.io.IOException;
import java.io.OutputStream;
import java.io.PrintStream;
import java.lang.classfile.AttributedElement;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.MethodModel;
import java.lang.classfile.MethodTransform;
import java.lang.classfile.attribute.UnknownAttribute;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Arrays;
import java.util.Map;
import java.util.TreeMap;
import java.util.regex.Pattern;

class CompareMethods {
    private static final ClassFile CF = ClassFile.of(
            ClassFile.ConstantPoolSharingOption.NEW_POOL,
            ClassFile.DebugElementsOption.DROP_DEBUG,
            ClassFile.LineNumbersOption.DROP_LINE_NUMBERS,
            ClassFile.StackMapsOption.DROP_STACK_MAPS);
    private static final Pattern SYMBOL = Pattern.compile("[A-Za-z0-9_.$/<>;()\\[\\]-]{1,2048}");

    private static void check(AttributedElement element) {
        if (element.attributes().stream().anyMatch(UnknownAttribute.class::isInstance))
            throw new IllegalArgumentException("unknown attribute");
    }

    record Parts(byte[] metadata, Map<String, byte[]> methods) {}

    private static Parts parts(byte[] bytes, MessageDigest hash) {
        var model = CF.parse(bytes);
        check(model);
        model.fields().forEach(CompareMethods::check);
        var metadata = CF.transformClass(model, (builder, element) -> {
            if (!(element instanceof MethodModel)) builder.with(element);
        });
        var methods = new TreeMap<String, byte[]>();
        int names = 0;
        for (var method : model.methods()) {
            check(method);
            method.code().ifPresent(CompareMethods::check);
            var key = method.methodName().stringValue() + method.methodType().stringValue();
            names += key.length();
            if (names > (4 << 20) || !SYMBOL.matcher(key).matches() || methods.containsKey(key))
                throw new IllegalArgumentException("unsupported signature");
            // A fresh pool per method resolves references and invokedynamic bootstrap
            // arguments without letting unrelated additions renumber every operand.
            var single = CF.build(model.thisClass().asSymbol(), builder ->
                    builder.transformMethod(method, MethodTransform.transformingCode(CodeTransform.ACCEPT_ALL)));
            methods.put(key, hash.digest(single));
        }
        return new Parts(hash.digest(metadata), methods);
    }

    private static String compare(Parts before, Parts after) {
        var changes = new StringBuilder();
        int same = 0;
        for (var entry : after.methods.entrySet()) {
            var old = before.methods.remove(entry.getKey());
            if (Arrays.equals(old, entry.getValue())) same++;
            else changes.append(old == null ? "\t+" : "\t~").append(entry.getKey());
        }
        before.methods.keySet().forEach(key -> changes.append("\t-").append(key));
        return (Arrays.equals(before.metadata, after.metadata) ? "same" : "metadata")
                + "\t" + same + changes;
    }

    private static byte[] read(DataInputStream input, int length) throws IOException {
        if (length < 0 || length > (32 << 20)) throw new IOException("invalid class length");
        var bytes = new byte[length];
        input.readFully(bytes);
        return bytes;
    }

    private static final class FramedOutput extends OutputStream {
        private final DataOutputStream wire;
        private final byte[] buffer = new byte[65536];
        private int used;

        FramedOutput(DataOutputStream wire) { this.wire = wire; }

        @Override
        public void write(int value) throws IOException {
            if (used == buffer.length) flush();
            buffer[used++] = (byte) value;
        }

        @Override
        public void write(byte[] value, int start, int count) throws IOException {
            while (count > 0) {
                if (used == buffer.length) flush();
                int amount = Math.min(count, buffer.length - used);
                System.arraycopy(value, start, buffer, used, amount);
                start += amount;
                count -= amount;
                used += amount;
            }
        }

        @Override
        public void flush() throws IOException {
            if (used == 0) return;
            wire.writeInt(used);
            wire.write(buffer, 0, used);
            wire.flush();
            used = 0;
        }

        void finish() throws IOException {
            flush();
            wire.writeInt(0);
            wire.flush();
        }
    }

    private static void readRequest(DataInputStream input, MessageDigest hash) throws IOException {
        int total = 0;
        for (int size; (size = input.readInt()) != 0;) {
            var before = read(input, size);
            var after = read(input, input.readInt());
            String row;
            try {
                row = compare(parts(before, hash), parts(after, hash));
            } catch (RuntimeException | StackOverflowError unsupported) {
                row = "review";
            }
            total += row.length() + 1;
            if (total > (8 << 20)) throw new IOException("method report exceeds 8 MiB");
            System.out.println(row);
        }
    }

    public static void main(String[] args) throws IOException, NoSuchAlgorithmException {
        var input = new DataInputStream(new BufferedInputStream(System.in));
        var hash = MessageDigest.getInstance("SHA-256");
        if (args.length == 1 && args[0].equals("--request-stream")) {
            var original = System.out;
            var wire = new DataOutputStream(original);
            while (true) {
                int count;
                try {
                    count = input.readInt();
                } catch (EOFException e) {
                    return;
                }
                if (count != 0) throw new IOException("Invalid reader options");
                var output = new FramedOutput(wire);
                var response = new PrintStream(output, false, original.charset());
                System.setOut(response);
                try {
                    readRequest(input, hash);
                    if (response.checkError()) throw new IOException("CompareMethods response failed");
                    output.finish();
                } finally {
                    System.setOut(original);
                }
            }
        }
        readRequest(input, hash);
    }
}
