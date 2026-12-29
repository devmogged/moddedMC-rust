// Read class-file annotations and directly referenced calls. No mod code is loaded or executed.
import java.io.BufferedInputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.io.IOException;
import java.io.OutputStream;
import java.io.PrintStream;
import java.lang.classfile.Annotation;
import java.lang.classfile.AnnotationValue;
import java.lang.classfile.AttributedElement;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassFile;
import java.lang.classfile.MethodModel;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.reflect.AccessFlag;
import java.util.ArrayList;
import java.util.Collection;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

// One bounded ASCII JSON row per candidate class. Keep annotation defaults implicit.
class ReadPortHooks {
    private static final int MAX_ROW = 2 << 20;
    private static final int MAX_OUTPUT = 32 << 20;
    private static final String MIXIN = "Lorg/spongepowered/asm/mixin/";
    private static final String EXTRAS = "Lcom/llamalad7/mixinextras/";
    private static final String ZETA = "Lorg/violetmoon/zeta/";
    private static final Set<String> SUBSCRIBE = Set.of(
            ZETA + "event/bus/PlayEvent;", ZETA + "event/bus/LoadEvent;",
            "Lnet/minecraftforge/eventbus/api/SubscribeEvent;",
            "Lnet/neoforged/bus/api/SubscribeEvent;",
            "Lnet/minecraftforge/eventbus/api/listener/SubscribeEvent;");
    private static final Set<String> BUSES = Set.of("net/minecraftforge/eventbus/api/IEventBus",
            "net/neoforged/bus/api/IEventBus");
    private static final Set<String> REGISTRATIONS = Set.of("register", "registerItem",
            "registerSimpleItem", "registerBlock", "registerSimpleBlock", "registerBlockItem",
            "registerSimpleBlockItem", "registerForHolder", "registerForHolderByKey", "create",
            "createItems", "createBlocks", "item", "block", "entity");

    private static void quote(StringBuilder out, String text) {
        if (text.length() > 8192 || out.length() > MAX_ROW) throw new IllegalArgumentException();
        out.append('"');
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c < ' ' || c > '~' || c == '"' || c == '\\') {
                out.append("\\u").append(Integer.toHexString(0x10000 + c), 1, 5);
            } else {
                out.append(c);
            }
        }
        out.append('"');
    }

    private static void json(StringBuilder out, Object value, int depth) {
        if (depth > 24 || out.length() > MAX_ROW) throw new IllegalArgumentException();
        if (value instanceof Map<?, ?> map) {
            out.append('{');
            boolean first = true;
            for (var entry : map.entrySet()) {
                if (!first) out.append(',');
                quote(out, entry.getKey().toString());
                out.append(':');
                json(out, entry.getValue(), depth + 1);
                first = false;
            }
            out.append('}');
        } else if (value instanceof Collection<?> values) {
            out.append('[');
            boolean first = true;
            for (var item : values) {
                if (!first) out.append(',');
                json(out, item, depth + 1);
                first = false;
            }
            out.append(']');
        } else if (value instanceof Annotation annotation) {
            var fields = new LinkedHashMap<String, Object>();
            fields.put("@", annotation.className().stringValue());
            for (var pair : annotation.elements()) {
                if (fields.put(pair.name().stringValue(), pair.value()) != null) throw new IllegalArgumentException();
            }
            json(out, fields, depth + 1);
        } else if (value instanceof AnnotationValue.OfAnnotation nested) {
            json(out, nested.annotation(), depth + 1);
        } else if (value instanceof AnnotationValue.OfArray array) {
            json(out, array.values(), depth + 1);
        } else if (value instanceof AnnotationValue.OfClass type) {
            quote(out, type.className().stringValue());
        } else if (value instanceof AnnotationValue.OfEnum e) {
            quote(out, e.constantName().stringValue());
        } else if (value instanceof AnnotationValue.OfConstant constant) {
            var literal = constant.resolvedValue();
            if (literal instanceof Integer || literal instanceof Boolean) out.append(literal);
            else quote(out, literal.toString());
        } else {
            quote(out, value.toString());
        }
    }

    private static List<Annotation> annotations(AttributedElement element) {
        var result = new ArrayList<Annotation>();
        element.findAttribute(Attributes.runtimeVisibleAnnotations()).ifPresent(a -> result.addAll(a.annotations()));
        element.findAttribute(Attributes.runtimeInvisibleAnnotations()).ifPresent(a -> result.addAll(a.annotations()));
        result.removeIf(a -> {
            String type = a.className().stringValue();
            return !type.startsWith(MIXIN) && !type.startsWith(EXTRAS) && !SUBSCRIBE.contains(type)
                    && !type.equals(ZETA + "module/ZetaLoadModule;") && !type.equals(ZETA + "config/Config;")
                    && !type.endsWith("/EventBusSubscriber;") && !type.endsWith("$EventBusSubscriber;")
                    && !type.equals("Lnet/neoforged/fml/common/Mod;")
                    && !type.endsWith("/OnlyIn;") && !type.equals("Lnet/fabricmc/api/Environment;");
        });
        return result;
    }

    static boolean registration(String owner, String name) {
        return REGISTRATIONS.contains(name) && (owner.startsWith("net/neoforged/neoforge/registries/DeferredRegister")
                || owner.startsWith("net/minecraftforge/registries/DeferredRegister")
                || owner.equals("net/minecraft/core/Registry")
                || owner.equals("net/minecraft/class_2378")
                || owner.endsWith("/Registrate") || owner.endsWith("/CreateRegistrate"));
    }

    // Direct member references for the update planner. Retain the descriptor to separate overloads.
    static void dependencies(MethodModel method, Map<String, Object> links) {
        var refs = new LinkedHashSet<String>();
        for (var op : method.code().orElseThrow()) {
            if (op instanceof InvokeInstruction call) {
                refs.add(call.owner().asInternalName() + "." + call.name().stringValue() + call.type().stringValue());
            } else if (op instanceof FieldInstruction field) {
                String access = field.opcode().name().startsWith("PUT") ? ">" : "<";
                refs.add(access + field.owner().asInternalName() + "." + field.name().stringValue()
                        + ":" + field.type().stringValue());
            } else if (op instanceof InvokeDynamicInstruction lambda) {
                for (var arg : lambda.bootstrapArgs()) {
                    if (arg instanceof DirectMethodHandleDesc impl && impl.owner().isClassOrInterface()) {
                        String owner = impl.owner().descriptorString();
                        refs.add(owner.substring(1, owner.length() - 1) + "." + impl.methodName() + impl.lookupDescriptor());
                    }
                    if (refs.size() > 128) break;
                }
            }
            if (refs.size() > 128) break;
        }
        if (!refs.isEmpty()) links.put(method.methodName().stringValue() + method.methodType().stringValue(), refs);
    }

    static Map<String, Object> method(MethodModel method, List<String> parents, Set<String> contracts,
                                      boolean module, Set<String> privateHelpers, Map<String, String> finalHelpers,
                                      Map<String, Object> access, Map<String, Object> effectAccess,
                                      Map<String, Object> effectVirtualAccess, int[] effectBudget) {
        var signature = method.methodName().stringValue() + method.methodType().stringValue();
        var overrides = new ArrayList<String>();
        if (method.code().isPresent() && !method.flags().has(AccessFlag.PRIVATE)
                && !method.flags().has(AccessFlag.STATIC) && !method.flags().has(AccessFlag.BRIDGE)) {
            for (var parent : parents) {
                var target = parent + "." + signature;
                if (contracts.contains(target)) overrides.add(target);
            }
        }
        var annotations = annotations(method);
        var calls = new LinkedHashSet<String>();
        // At most one operand per exact JVM call is useful. A repeat (even with
        // the same constant), a label or another instruction makes it ambiguous.
        var operands = new LinkedHashMap<String, String>();
        var listeners = new ArrayList<List<String>>();
        var listenerEffects = new ArrayList<List<String>>();
        var registrations = new LinkedHashMap<String, Integer>();
        boolean hooked = !annotations.isEmpty() || !overrides.isEmpty();
        var reads = new LinkedHashSet<String>();
        var effectRefs = new LinkedHashSet<String>();
        var effectVirtual = new LinkedHashSet<String>();
        boolean finalEffectBody = finalHelpers.containsKey(signature);
        boolean exactEffectBody = hooked || finalEffectBody || (!signature.startsWith("<")
                && (method.flags().has(AccessFlag.STATIC) || method.flags().has(AccessFlag.PRIVATE)));
        if (method.code().isPresent()) {
            String event = "", handle = "", parameter = "", fieldArg = "";
            String adjacentEvent = "", callbackEvent = "";
            boolean staticHandle = false;
            for (var op : method.code().get()) {
                // Keep the stronger callback proof separate from the historical
                // listener hint. A load, store, instanceof, label or other real
                // instruction can change the actual operand association.
                if (op instanceof java.lang.classfile.instruction.LabelTarget
                        || op instanceof java.lang.classfile.Instruction
                            && !(op instanceof InvokeInstruction)
                            && !(op instanceof InvokeDynamicInstruction)
                            && !(op instanceof FieldInstruction field
                                && field.opcode().name().equals("GETSTATIC"))
                            && !(op instanceof java.lang.classfile.instruction.TypeCheckInstruction check
                                && check.opcode().name().equals("CHECKCAST"))) {
                    staticHandle = false;
                    adjacentEvent = "";
                    callbackEvent = "";
                }
                // A bounded slice for configuration triage, independent of --methods.
                if ((module || hooked) && reads.size() <= 64 && op instanceof FieldInstruction field
                        && field.opcode().name().startsWith("GET")) {
                    reads.add(field.owner().asInternalName() + "." + field.name().stringValue()
                            + ":" + field.type().stringValue());
                }
                String previous = fieldArg;
                fieldArg = "";
                if (op instanceof FieldInstruction field && field.opcode().name().equals("GETSTATIC")) {
                    if (hooked)
                        fieldArg = field.owner().asInternalName() + "." + field.name().stringValue() + ":"
                                + field.type().stringValue();
                    event = field.type().equalsString("Lnet/fabricmc/fabric/api/event/Event;")
                            ? field.owner().asInternalName() + "." + field.name().stringValue() : "";
                    adjacentEvent = event;
                    callbackEvent = "";
                    staticHandle = false;
                    handle = "";
                    parameter = "";
                } else if (op instanceof InvokeDynamicInstruction lambda) {
                    handle = "";
                    parameter = "";
                    staticHandle = false;
                    // Only the noncapturing adjacent Fabric call has a proven
                    // exact static event receiver, not just a remembered field.
                    callbackEvent = lambda.type().stringValue().startsWith("()") ? adjacentEvent : "";
                    adjacentEvent = "";
                    if (lambda.bootstrapMethod().owner().descriptorString().equals("Ljava/lang/invoke/LambdaMetafactory;")
                            && lambda.bootstrapArgs().size() >= 3
                            && lambda.bootstrapArgs().get(1) instanceof DirectMethodHandleDesc impl
                            && lambda.bootstrapArgs().get(2) instanceof MethodTypeDesc callback) {
                        handle = impl.owner().descriptorString() + impl.methodName() + impl.lookupDescriptor();
                        staticHandle = impl.refKind() == java.lang.invoke.MethodHandleInfo.REF_invokeStatic
                                && lambda.bootstrapMethod().methodName().equals("metafactory")
                                && lambda.bootstrapArgs().size() == 3;
                        // The instantiated SAM type excludes the receiver and captured arguments.
                        if (callback.parameterCount() == 1 && callback.parameterType(0).isClassOrInterface())
                            parameter = callback.parameterType(0).descriptorString();
                    } else {
                        event = "";
                    }
                } else if (op instanceof InvokeInstruction call) {
                    var owner = call.owner().asInternalName();
                    var name = call.name().stringValue();
                    String ref = owner + "." + name + call.type().stringValue();
                    String opcode = call.opcode().name();
                    // Only same-class private declarations have an exact non-static target here.
                    // Ordinary virtual/interface calls and private nestmate calls stay uninspected.
                    if ((module || hooked) && reads.size() <= 64 && (opcode.equals("INVOKESTATIC")
                            || (opcode.equals("INVOKEVIRTUAL") || opcode.equals("INVOKESPECIAL"))
                                && privateHelpers.contains(ref)))
                        reads.add(ref);
                    // Static and same-class private calls have an exact target.
                    // Record virtual calls separately; archive-level final declaration
                    // proof is required before treating one as an exact local edge.
                    if (contracts.contains("helper-effects") && exactEffectBody
                            && effectBudget[0] >= 0 && effectRefs.size() + effectVirtual.size() <= 64) {
                        if (contracts.contains("effect:" + ref)
                                || (!owner.startsWith("java/") && !owner.startsWith("jdk/")
                                    && (opcode.equals("INVOKESTATIC")
                                        || (opcode.equals("INVOKEVIRTUAL") || opcode.equals("INVOKESPECIAL"))
                                            && privateHelpers.contains(ref)))) {
                            effectRefs.add(ref);
                        } else if (opcode.equals("INVOKEVIRTUAL")
                                && !owner.startsWith("java/") && !owner.startsWith("jdk/")) {
                            effectVirtual.add(ref);
                        }
                    }
                    if (hooked && calls.size() < 129) calls.add(ref);
                    if (hooked && (name.equals("getPlayerPOVHitResult") || name.equals("is"))
                            && (operands.size() < 16 || operands.containsKey(ref)))
                        operands.merge(ref, previous, (left, right) -> "");
                    if (registration(owner, name)) registrations.merge(ref, 1, Integer::sum);
                    boolean fabric = owner.equals("net/fabricmc/fabric/api/event/Event") && name.equals("register");
                    if (fabric || (BUSES.contains(owner) && (name.equals("addListener")
                            || name.equals("addGenericListener") || name.equals("register")))) {
                        String target = fabric ? event : name.equals("register") ? "" : parameter;
                        listeners.add(List.of(ref, target, handle));
                        // An adjacent LambdaMetafactory static method handle is
                        // callback evidence, not execution at registration time.
                        String descriptor = call.type().stringValue();
                        boolean exactRegistration = fabric
                                ? descriptor.equals("(Ljava/lang/Object;)V") && target.equals(callbackEvent)
                                : (name.equals("addListener") || name.equals("addGenericListener"))
                                    && descriptor.endsWith("Ljava/util/function/Consumer;)V");
                        if (contracts.contains("helper-effects") && staticHandle && exactRegistration
                                && !target.isEmpty() && !handle.isEmpty()) {
                            int cost = 6 * (ref.length() + target.length() + handle.length()) + 24;
                            if (effectBudget[0] >= cost && listenerEffects.size() < 128) {
                                listenerEffects.add(List.of(ref, target, handle));
                                effectBudget[0] -= cost;
                            } else {
                                effectBudget[0] = -1;
                            }
                        }
                    }
                    // These are adjacent call-site hints. Do not carry them into another invocation.
                    event = "";
                    handle = "";
                    parameter = "";
                    staticHandle = false;
                    adjacentEvent = "";
                    callbackEvent = "";
                } else if (op instanceof java.lang.classfile.Instruction
                        && !(op instanceof java.lang.classfile.instruction.LoadInstruction)
                        && !(op instanceof java.lang.classfile.instruction.TypeCheckInstruction)
                        || op instanceof java.lang.classfile.instruction.LabelTarget) {
                    event = "";
                    handle = "";
                    parameter = "";
                }
            }
        }
        if (!reads.isEmpty()) access.put(signature, reads);
        if (!effectRefs.isEmpty() || !effectVirtual.isEmpty()) {
            // Separate virtual symbols can never alias a raw static symbol. All
            // extra keys and edges share the existing bounded declaration budget.
            effectBudget[0] -= signature.length() * 6 * ((effectRefs.isEmpty() ? 0 : 1)
                    + (effectVirtual.isEmpty() ? 0 : 1) + (finalEffectBody ? 1 : 0)) + 64;
            for (var ref : effectRefs) effectBudget[0] -= ref.length() * 6 + 8;
            for (var ref : effectVirtual) effectBudget[0] -= ref.length() * 6 + 8;
            if (effectBudget[0] >= 0) {
                if (!effectRefs.isEmpty()) effectAccess.put(signature, effectRefs);
                if (!effectVirtual.isEmpty()) effectVirtualAccess.put(signature, effectVirtual);
            }
        }
        if (!hooked && registrations.isEmpty() && listeners.isEmpty()) return null;
        var row = new LinkedHashMap<String, Object>();
        row.put("method", signature);
        if (!overrides.isEmpty()) row.put("overrides", overrides);
        if (hooked) {
            row.put("annotations", annotations);
            row.put("calls", calls);
            if (operands.keySet().stream().anyMatch(k -> k.contains(".getPlayerPOVHitResult(")))
                row.put("operands", operands);
        }
        if (!listeners.isEmpty()) row.put("listeners", listeners);
        if (!listenerEffects.isEmpty()) row.put("listener_effects", listenerEffects);
        if (!registrations.isEmpty()) row.put("registrations", registrations);
        return row;
    }

    static String read(byte[] bytes, Set<String> contracts) {
        var model = ClassFile.of().parse(bytes);
        var annotations = annotations(model);
        var parents = new ArrayList<String>();
        model.superclass().ifPresent(base -> parents.add(base.asInternalName()));
        for (var base : model.interfaces()) parents.add(base.asInternalName());
        var config = new LinkedHashMap<String, Object>();
        for (var field : model.fields()) {
            // A declaration is a read target, not proof of the default or that
            // the subscribing method is enabled. The spec reader proves those operands.
            if (field.flags().has(AccessFlag.STATIC) && field.flags().has(AccessFlag.FINAL)
                    && contracts.contains(field.fieldType().stringValue())) {
                config.put(field.fieldName().stringValue() + ":" + field.fieldType().stringValue(),
                        Map.of("source", "static_final_spec_declaration"));
            }
            for (var annotation : annotations(field)) {
                if (annotation.className().equalsString(ZETA + "config/Config;")) {
                    config.put(field.fieldName().stringValue() + ":" + field.fieldType().stringValue(), annotation);
                }
            }
        }
        boolean module = !config.isEmpty() || annotations.stream()
                .anyMatch(a -> a.className().equalsString(ZETA + "module/ZetaLoadModule;"));
        String owner = model.thisClass().asInternalName();
        var privateHelpers = new LinkedHashSet<String>();
        var finalHelpers = new LinkedHashMap<String, String>();
        boolean finalClass = model.flags().has(AccessFlag.FINAL);
        var declarations = new LinkedHashSet<String>();
        for (var method : model.methods()) {
            String name = method.methodName().stringValue();
            String signature = name + method.methodType().stringValue();
            if (!declarations.add(signature)) throw new IllegalArgumentException("duplicate method signature");
            if (method.code().isPresent() && method.flags().has(AccessFlag.PRIVATE)
                    && !method.flags().has(AccessFlag.STATIC) && !method.flags().has(AccessFlag.BRIDGE)
                    && !name.startsWith("<")) {
                privateHelpers.add(owner + "." + name + method.methodType().stringValue());
            }
            if (method.code().isPresent() && (finalClass || method.flags().has(AccessFlag.FINAL))
                    && !method.flags().has(AccessFlag.STATIC) && !method.flags().has(AccessFlag.PRIVATE)
                    && !method.flags().has(AccessFlag.BRIDGE) && !name.startsWith("<")) {
                finalHelpers.put(signature, finalClass ? "final_class" : "final_method");
            }
        }
        var access = new LinkedHashMap<String, Object>();
        var effectAccess = new LinkedHashMap<String, Object>();
        var effectVirtualAccess = new LinkedHashMap<String, Object>();
        int[] effectBudget = {64 << 10};
        var methods = new ArrayList<Map<String, Object>>();
        var links = new LinkedHashMap<String, Object>();
        for (var method : model.methods()) {
            if (contracts.contains("trace") && method.code().isPresent()) dependencies(method, links);
            var row = method(method, parents, contracts, module, privateHelpers, finalHelpers, access, effectAccess, effectVirtualAccess, effectBudget);
            if (row != null) methods.add(row);
        }
        var result = new LinkedHashMap<String, Object>();
        result.put("owner", owner);
        result.put("annotations", annotations);
        if (!config.isEmpty()) result.put("config", config);
        if (!links.isEmpty()) result.put("links", links);
        if (!access.isEmpty()) result.put("access", access);
        if (!effectAccess.isEmpty()) result.put("effect_access", effectAccess);
        if (!effectVirtualAccess.isEmpty()) result.put("effect_virtual", effectVirtualAccess);
        var effectFinal = new LinkedHashMap<String, String>();
        for (var entry : finalHelpers.entrySet()) {
            if (effectAccess.containsKey(entry.getKey()) || effectVirtualAccess.containsKey(entry.getKey()))
                effectFinal.put(entry.getKey(), entry.getValue());
        }
        if (!effectFinal.isEmpty()) result.put("effect_final", effectFinal);
        if (effectBudget[0] < 0) result.put("effect_truncated", true);
        result.put("methods", methods);
        var line = new StringBuilder();
        try {
            json(line, result, 0);
        } catch (IllegalArgumentException tooLarge) {
            boolean removed = result.remove("effect_access") != null;
            removed |= result.remove("effect_virtual") != null;
            removed |= result.remove("effect_final") != null;
            for (var method : methods) removed |= method.remove("listener_effects") != null;
            if (!removed) throw tooLarge;
            result.put("effect_truncated", true);
            line.setLength(0);
            json(line, result, 0);
        }
        return line.toString();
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

    private static void readRequest(DataInputStream input, Set<String> contracts) throws IOException {
        int emitted = 0;
        for (int size; (size = input.readInt()) != 0; ) {
            if (size < 0 || size > 32 << 20) throw new IOException("invalid class length");
            byte[] bytes = new byte[size];
            input.readFully(bytes);
            String line;
            try {
                line = read(bytes, contracts);
            } catch (RuntimeException | StackOverflowError unsupported) {
                line = "{\"review\":true}";
            }
            emitted += line.length() + 1;
            if (emitted > MAX_OUTPUT) throw new IOException("hook index too large");
            System.out.println(line);
        }
    }

    public static void main(String[] args) throws IOException {
        var input = new DataInputStream(new BufferedInputStream(System.in));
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
                if (count < 0 || count > 512) throw new IOException("invalid reader options");
                var options = new LinkedHashSet<String>();
                for (int i = 0; i < count; i++) {
                    String option = input.readUTF();
                    if (option.length() > 1024) throw new IOException("invalid reader option length");
                    options.add(option);
                }
                var output = new FramedOutput(wire);
                var response = new PrintStream(output, false, original.charset());
                System.setOut(response);
                try {
                    readRequest(input, Set.copyOf(options));
                    if (response.checkError()) throw new IOException("hook response failed");
                    output.finish();
                } finally {
                    System.setOut(original);
                }
            }
        }
        readRequest(input, Set.of(args));
    }
}
