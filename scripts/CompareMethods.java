// Compare class files as data. No release classes are linked or loaded.
import java.io.BufferedInputStream;
import java.io.DataInputStream;
import java.io.IOException;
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

    public static void main(String[] args) throws IOException, NoSuchAlgorithmException {
        var input = new DataInputStream(new BufferedInputStream(System.in));
        var hash = MessageDigest.getInstance("SHA-256");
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
}
