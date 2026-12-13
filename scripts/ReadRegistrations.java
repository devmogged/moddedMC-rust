// Print the straight-line instructions needed by port_items.py. The mod is
// input to ClassFile.parse, never part of the class path or a ClassLoader.
import java.io.DataInputStream;
import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.constant.DirectMethodHandleDesc;
import java.util.regex.Pattern;

class ReadRegistrations {
    static long emitted;
    // One tab-delimited row per method. Unusual names and constants are opaque.
    static final Pattern SYMBOL = Pattern.compile("[A-Za-z0-9_.<>$/();\\[\\]-]{1,512}");

    static String symbol(String symbol) {
        return SYMBOL.matcher(symbol).matches() ? symbol : "?";
    }

    static String describe(Instruction op) {
        var name = op.opcode().name();
        return switch (op) {
            case FieldInstruction f -> name + " " + symbol(f.owner().asInternalName())
                    + " " + symbol(f.name().stringValue()) + " " + symbol(f.type().stringValue());
            case InvokeInstruction m -> name + " " + symbol(m.owner().asInternalName())
                    + " " + symbol(m.name().stringValue()) + " " + symbol(m.type().stringValue());
            case InvokeDynamicInstruction d -> {
                // An uncaptured Java Supplier lambda, not an arbitrary bootstrap.
                if (!d.name().equalsString("get") || !d.type().equalsString("()Ljava/util/function/Supplier;")
                        || !d.bootstrapMethod().owner().descriptorString().equals("Ljava/lang/invoke/LambdaMetafactory;")
                        || !d.bootstrapMethod().methodName().equals("metafactory")
                        || d.bootstrapArgs().size() != 3
                        || !(d.bootstrapArgs().get(1) instanceof DirectMethodHandleDesc handle)
                        || handle.kind() != DirectMethodHandleDesc.Kind.STATIC) yield "?";
                var owner = handle.owner().descriptorString();
                yield "SUPPLIER " + symbol(owner.substring(1, owner.length() - 1))
                        + " " + symbol(handle.methodName()) + " " + symbol(handle.lookupDescriptor());
            }
            case ConstantInstruction c -> switch (c.constantValue()) {
                case String s -> "STRING " + symbol(s);
                case Integer n -> "INT " + n;
                case Float f when Float.isFinite(f) -> "FLOAT " + f;
                default -> "?";
            };
            case NewObjectInstruction n -> "NEW " + symbol(n.className().asInternalName());
            default -> name;
        };
    }

    static void read(byte[] bytes) throws IOException {
        var model = ClassFile.of().parse(bytes);
        String owner = symbol(model.thisClass().asInternalName());
        if (owner.equals("?")) return;
        for (var method : model.methods()) {
            if (!method.flags().has(java.lang.reflect.AccessFlag.STATIC) || method.code().isEmpty()) continue;
            String name = symbol(method.methodName().stringValue());
            String type = symbol(method.methodType().stringValue());
            if (name.equals("?") || type.equals("?")) continue;
            if (!name.equals("<clinit>") && !type.endsWith("/Item;") && !type.endsWith("/Item$Properties;")
                    && !type.endsWith("/FoodProperties;") && !type.endsWith("/Block;")
                    && !type.startsWith("(Ljava/lang/String;Ljava/util/function/Supplier;)")) continue;
            CodeModel code = method.code().orElseThrow();
            // Branches, exception handlers and jumps can turn a literal registration into a conditional one.
            if (!code.exceptionHandlers().isEmpty()) continue;
            var line = new StringBuilder(owner).append('\t').append(name).append('\t').append(type);
            boolean straight = true;
            for (var element : code) {
                if (!(element instanceof Instruction op)) continue;
                switch (op.opcode().kind()) {
                    case BRANCH, LOOKUP_SWITCH, TABLE_SWITCH, DISCONTINUED_JSR, DISCONTINUED_RET, THROW_EXCEPTION -> straight = false;
                    default -> {}
                }
                line.append('\t').append(describe(op));
                if (line.length() > 4 * 1024 * 1024) throw new IOException("Oversized method");
            }
            if (straight) {
                emitted += line.length() + 1;
                if (emitted > 32 * 1024 * 1024) throw new IOException("Oversized registration index");
                System.out.println(line);
            }
        }
    }

    public static void main(String[] args) throws IOException {
        var input = new DataInputStream(System.in);
        for (int size; (size = input.readInt()) != 0; ) {
            if (size < 0 || size > 32 * 1024 * 1024) throw new IOException("Invalid class length");
            var bytes = new byte[size];
            input.readFully(bytes);
            read(bytes);
        }
    }
}
