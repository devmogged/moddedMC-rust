// Print straight-line declarations for the native importer. The mod is
// input to ClassFile.parse, never part of the class path or a ClassLoader.
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.io.IOException;
import java.io.OutputStream;
import java.io.PrintStream;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.Label;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.NewReferenceArrayInstruction;
import java.lang.classfile.instruction.SwitchCase;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.HashMap;
import java.util.HashSet;
import java.util.HexFormat;
import java.util.List;
import java.util.Set;
import java.util.regex.Pattern;

class ReadRegistrations {
    static long emitted;
    static final String DEFERRED_BLOCK = "Lnet/neoforged/neoforge/registries/DeferredBlock;";
    static final String FORGE_HOLDER = "Lnet/minecraftforge/registries/RegistryObject;";
    static final String DISPATCH = "(I" + FORGE_HOLDER + ")Ljava/util/function/Supplier;";
    static final String MATERIAL = "Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;";
    static final String LIGHT = "(Lnet/minecraft/world/level/block/state/BlockState;)I";
    static final String LOCATION = "Lnet/minecraft/resources/ResourceLocation;";
    static final String ITEM_FOOD = "(Lnet/minecraft/world/item/ItemStack;)Z";
    static final String INTERACT = "(Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/InteractionHand;)Lnet/minecraft/world/InteractionResult;";
    static final String TAG_KEY = "Lnet/minecraft/tags/TagKey;";
    static final String INGREDIENT = "Lnet/minecraft/world/item/crafting/Ingredient;";
    static final String PUZZLES = "Lfuzs/puzzleslib/api/init/v3/registry/RegistryManager;";
    static final String ENTITY = "Lnet/minecraft/world/entity/EntityType";
    static final String ATTRIBUTE_BUILDER = "Lnet/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder;";
    static final String ARCH = "Ldev/architectury/registry/registries/";
    static final String SUPPLIER = "Ljava/util/function/Supplier;";
    static final String EGG_ARGS = SUPPLIER + "IILnet/minecraft/world/item/Item$Properties;";
    // One tab-delimited row per method. Unusual names and constants are opaque.
    static final Pattern SYMBOL = Pattern.compile("[A-Za-z0-9_.<>$/();\\[\\]-]{1,512}");

    static String symbol(String symbol) {
        return SYMBOL.matcher(symbol).matches() ? symbol : "?";
    }

    static String describe(Instruction op) {
        return describe(op, false);
    }

    static String describe(Instruction op, boolean typed) {
        var name = op.opcode().name();
        return switch (op) {
            case FieldInstruction f -> name + " " + symbol(f.owner().asInternalName())
                    + " " + symbol(f.name().stringValue()) + " " + symbol(f.type().stringValue());
            case InvokeInstruction m -> name + " " + symbol(m.owner().asInternalName())
                    + " " + symbol(m.name().stringValue()) + " " + symbol(m.type().stringValue());
            case InvokeDynamicInstruction d -> {
                // A single literal prefix or suffix applied to the supplied registry path.
                if (typed && d.type().equalsString("(Ljava/lang/String;)Ljava/lang/String;")
                        && d.bootstrapMethod().owner().descriptorString().equals("Ljava/lang/invoke/StringConcatFactory;")
                        && d.bootstrapMethod().methodName().equals("makeConcatWithConstants")
                        && d.bootstrapArgs().size() == 1 && d.bootstrapArgs().getFirst() instanceof String pattern
                        && pattern.length() <= 256 && pattern.matches("[a-z0-9_./-]*\\x01[a-z0-9_./-]*"))
                    yield "EGG_NAME " + pattern.replace((char) 1, '$');
                if (typed && d.name().equalsString("accept")
                        && d.type().stringValue().endsWith("/event/entity/EntityAttributeCreationEvent;)Ljava/util/function/BiConsumer;"))
                    yield tableLambda(d);
                boolean egg = typed && d.name().equalsString("get")
                        && d.type().equalsString("(Lnet/minecraftforge/registries/RegistryObject;II)Ljava/util/function/Supplier;");
                // Keep a captured block holder distinct from an ordinary item supplier.
                boolean supplier = d.name().equalsString("get") && d.type().equalsString("()Ljava/util/function/Supplier;");
                boolean light = d.name().equalsString("applyAsInt")
                        && d.type().equalsString("()Ljava/util/function/ToIntFunction;");
                boolean pathSupplier = typed && d.name().equalsString("get")
                        && d.type().equalsString("(Ljava/lang/String;)Ljava/util/function/Supplier;");
                boolean entityFactory = typed && (d.name().equalsString("create") || d.name().equalsString("m_20721_"))
                        && d.type().equalsString("()" + ENTITY + "$EntityFactory;");
                boolean captured = d.name().equalsString("get")
                        && (d.type().equalsString("(Ljava/util/function/Supplier;)Ljava/util/function/Supplier;")
                            || d.type().equalsString("(" + FORGE_HOLDER + ")Ljava/util/function/Supplier;")
                            || d.type().equalsString("(" + DEFERRED_BLOCK + ")Ljava/util/function/Supplier;"));
                boolean edible = typed && d.name().equalsString("get")
                        && d.type().equalsString("(" + FORGE_HOLDER
                            + "Lnet/minecraft/world/food/FoodProperties;)Ljava/util/function/Supplier;");
                boolean factory = d.name().equalsString("apply")
                        && (d.type().equalsString("()Lcom/tterrag/registrate/util/nullness/NonNullFunction;")
                            || d.type().equalsString("()Lcom/tterrag/registrate/util/nullness/NonNullUnaryOperator;")
                            || d.type().equalsString("()Ljava/util/function/Function;"));
                if ((!supplier && !factory && !captured && !edible && !pathSupplier && !entityFactory && !egg && !light)
                        || !d.bootstrapMethod().owner().descriptorString().equals("Ljava/lang/invoke/LambdaMetafactory;")
                        || !d.bootstrapMethod().methodName().equals("metafactory")
                        || d.bootstrapArgs().size() != 3
                        || !(d.bootstrapArgs().get(1) instanceof DirectMethodHandleDesc handle)) yield "?";
                if (supplier && handle.kind() == DirectMethodHandleDesc.Kind.CONSTRUCTOR
                        && handle.lookupDescriptor().equals("()V")) {
                    var target = handle.owner().descriptorString();
                    yield "NEW_SUPPLIER " + symbol(target.substring(1, target.length() - 1));
                }
                if (entityFactory) {
                    if (handle.kind() != DirectMethodHandleDesc.Kind.CONSTRUCTOR) yield "?";
                } else if (handle.kind() != DirectMethodHandleDesc.Kind.STATIC
                        && !(factory && handle.kind() == DirectMethodHandleDesc.Kind.CONSTRUCTOR)) yield "?";
                var owner = handle.owner().descriptorString();
                String kind = entityFactory ? "ENTITY_FACTORY " : egg ? "EGG_SUPPLIER " : pathSupplier ? "PATH_SUPPLIER "
                        : supplier ? "SUPPLIER " : captured ? "CAPTURE " : edible ? "EDIBLE_CAPTURE "
                        : light ? "LIGHT " : "FACTORY ";
                yield kind + symbol(owner.substring(1, owner.length() - 1))
                        + " " + symbol(handle.methodName()) + " " + symbol(handle.lookupDescriptor());
            }
            case ConstantInstruction c -> name.equals("ACONST_NULL") ? name : switch (c.constantValue()) {
                case String s when s.isEmpty() -> "EMPTY_STRING";
                case String s when s.length() <= 256 && s.matches("[a-z0-9_-]+:") ->
                    "NAMESPACE_PREFIX " + s.substring(0, s.length() - 1);
                case String s -> "STRING " + symbol(s);
                case Integer n -> "INT " + n;
                case Float f when Float.isFinite(f) -> "FLOAT " + f;
                case Double d when Double.isFinite(d) -> "DOUBLE " + d;
                default -> "?";
            };
            case java.lang.classfile.instruction.TypeCheckInstruction t when typed && t.opcode() == java.lang.classfile.Opcode.CHECKCAST ->
                    "CHECKCAST " + symbol(t.type().asInternalName());
            case NewObjectInstruction n -> "NEW " + symbol(n.className().asInternalName());
            case NewReferenceArrayInstruction a -> "ANEWARRAY " + symbol(a.componentType().asInternalName());
            default -> name;
        };
    }

    static void emitGoal(StringBuilder row) throws IOException {
        emitted += row.length() + 1;
        if (emitted > 32 * 1024 * 1024) throw new IOException("Oversized registration index");
        System.out.println(row);
    }

    // A reviewed goal may ask its owning mob for a scalar decision. Keep the
    // call sites separate from the implementations until the factory is known.
    static void goalDecisions(java.lang.classfile.ClassModel model, String owner, boolean directGoal)
            throws IOException {
        boolean participant = !model.interfaces().isEmpty() && model.methods().stream().anyMatch(m ->
                (m.methodName().equalsString("registerGoals") || m.methodName().equalsString("m_8099_"))
                        && m.methodType().equalsString("()V"));
        if (participant) {
            for (var type : model.interfaces()) {
                String iface = symbol(type.asInternalName());
                if (!iface.equals("?")) emitGoal(new StringBuilder(owner).append("\t<implementsGoal>\t").append(iface));
            }
        }
        if (!participant && !directGoal) return;
        for (var method : model.methods()) {
            String name = symbol(method.methodName().stringValue());
            String type = symbol(method.methodType().stringValue());
            if (name.equals("?") || type.equals("?") || method.code().isEmpty()) continue;
            var code = method.code().get();
            if (directGoal) {
                var calls = new java.util.TreeSet<String>();
                for (var element : code) {
                    if (element instanceof InvokeInstruction i && i.opcode() == java.lang.classfile.Opcode.INVOKEINTERFACE
                            && (i.type().equalsString("()Z") || i.type().equalsString("()I")))
                        calls.add(describe(i));
                }
                if (!calls.isEmpty())
                    emitGoal(new StringBuilder(owner).append("\t<goalCalls>\t").append(name).append(type)
                            .append('\t').append(String.join("\t", calls)));
            }
            if (!participant || !(type.equals("()Z") || type.equals("()I"))) continue;
            var row = new StringBuilder(owner).append("\t<goalDecision>\t").append(name).append(type);
            var flags = method.flags();
            if (flags.has(java.lang.reflect.AccessFlag.PUBLIC)
                    && flags.flags().stream().allMatch(flag -> flag == java.lang.reflect.AccessFlag.PUBLIC
                            || flag == java.lang.reflect.AccessFlag.FINAL)
                    && method.attributes().stream().allMatch(CodeModel.class::isInstance)
                    && code.exceptionHandlers().isEmpty()) {
                var ops = code.elementStream().filter(Instruction.class::isInstance).limit(3).toList();
                if (ops.size() == 2 && ops.getFirst() instanceof ConstantInstruction c
                        && c.constantValue() instanceof Integer n
                        && ops.getLast() instanceof Instruction ret && ret.opcode() == java.lang.classfile.Opcode.IRETURN
                        && (type.equals("()I") || n == 0 || n == 1)) {
                    emitGoal(row.append("\tINT ").append(n));
                    continue;
                }
            }
            emitGoal(row.append("\tREVIEW"));
        }
    }

    static void goals(java.lang.classfile.ClassModel model, String owner, boolean behavior) throws IOException {
        boolean directGoal = model.superclass().map(c -> c.asInternalName().equals("net/minecraft/world/entity/ai/goal/Goal"))
                .orElse(false);
        goalDecisions(model, owner, directGoal);
        boolean panic = model.superclass().map(c -> c.asInternalName().equals("net/minecraft/world/entity/ai/goal/PanicGoal"))
                .orElse(false) && model.methods().size() == 2 && model.fields().size() == 1
                && model.fields().getFirst().flags().has(java.lang.reflect.AccessFlag.PRIVATE)
                && model.fields().getFirst().flags().has(java.lang.reflect.AccessFlag.FINAL)
                && !model.fields().getFirst().flags().has(java.lang.reflect.AccessFlag.STATIC);
        boolean navigationFactory = model.methods().stream().anyMatch(m ->
                m.methodName().equalsString("createNavigation") || m.methodName().equalsString("m_6037_"));
        boolean swimmer = behavior && model.methods().stream().flatMap(m -> m.code().stream())
                .anyMatch(code -> code.elementStream().anyMatch(e -> e instanceof FieldInstruction f
                        && f.opcode() == java.lang.classfile.Opcode.PUTFIELD
                        && f.type().equalsString("Lnet/minecraft/world/entity/ai/control/MoveControl;")));
        for (var entry : model.constantPool()) {
            if (entry instanceof java.lang.classfile.constantpool.ClassEntry type
                    && type.asInternalName().equals("net/minecraft/world/entity/ai/control/SmoothSwimmingMoveControl")) {
                swimmer = true;
                break;
            }
        }
        if (swimmer && model.fields().stream().anyMatch(f ->
                f.fieldName().equalsString("moveControl") || f.fieldName().equalsString("f_21342_")))
            emitGoal(new StringBuilder(owner).append("\t<dynamicController>\t<shadow>\tCONTROL_FLOW"));
        for (var method : model.methods()) {
            String name = symbol(method.methodName().stringValue());
            String descriptor = symbol(method.methodType().stringValue());
            if (panic) {
                // The recognizer checks the complete subclass, including unexpected overrides.
                tableMethod(owner, method, name, descriptor);
                continue;
            }
            if ((name.equals("isBaby") || name.equals("m_6162_")) && descriptor.equals("()Z"))
                emitGoal(new StringBuilder(owner).append("\t<customAge>\t").append(name));
            boolean constructor = swimmer && name.equals("<init>");
            boolean navigation = (name.equals("createNavigation") || name.equals("m_6037_"))
                    && descriptor.equals("(Lnet/minecraft/world/level/Level;)Lnet/minecraft/world/entity/ai/navigation/PathNavigation;");
            if (navigationFactory && method.code().isPresent()
                    && method.code().get().elementStream().anyMatch(e -> e instanceof FieldInstruction f
                    && f.opcode() == java.lang.classfile.Opcode.PUTFIELD
                    && f.type().equalsString("Lnet/minecraft/world/entity/ai/navigation/PathNavigation;")))
                emitGoal(new StringBuilder(owner).append("\t<dynamicNavigation>\t").append(name)
                        .append(descriptor).append("\tCONTROL_FLOW"));
            if (swimmer && !constructor && method.code().isPresent()
                    && method.code().get().elementStream().anyMatch(e -> e instanceof FieldInstruction f
                    && f.opcode() == java.lang.classfile.Opcode.PUTFIELD
                    && f.type().equalsString("Lnet/minecraft/world/entity/ai/control/MoveControl;")))
                emitGoal(new StringBuilder(owner).append("\t<dynamicController>\t").append(name)
                        .append(descriptor).append("\tCONTROL_FLOW"));
            boolean registration = (name.equals("registerGoals") || name.equals("m_8099_")) && descriptor.equals("()V");
            boolean detail = directGoal && switch (name) {
                case "<init>", "requiresUpdateEveryTick", "m_183429_", "isInterruptable", "m_6767_",
                     "getFlags", "m_7684_", "setFlags", "m_7021_" -> true;
                default -> false;
            };
            if (method.flags().has(java.lang.reflect.AccessFlag.STATIC)) continue;
            boolean travel = (name.equals("travel") || name.equals("m_7023_"))
                    && descriptor.equals("(Lnet/minecraft/world/phys/Vec3;)V");
            boolean offspring = (name.equals("getBreedOffspring") || name.equals("m_142606_"))
                    && descriptor.equals("(Lnet/minecraft/server/level/ServerLevel;Lnet/minecraft/world/entity/AgeableMob;)"
                            + "Lnet/minecraft/world/entity/AgeableMob;");
            if (behavior && (travel || offspring)) {
                tableMethod(owner, method, name, descriptor);
                continue;
            }
            if (!detail && !registration && !constructor && !navigation) {
                if (directGoal && method.code().isPresent() && method.code().get().elementStream().anyMatch(
                        e -> e instanceof InvokeInstruction i && (i.name().equalsString("setFlags") || i.name().equalsString("m_7021_"))))
                    emitGoal(new StringBuilder(owner).append("\t<dynamicFlags>\t").append(name)
                            .append(descriptor).append("\tCONTROL_FLOW"));
                continue;
            }
            straightMethod(owner, method, detail, navigation, registration);
        }
    }

    static void straightMethod(String owner, java.lang.classfile.MethodModel method,
                               boolean scalar, boolean reference, boolean typed) throws IOException {
        String name = symbol(method.methodName().stringValue());
        String descriptor = symbol(method.methodType().stringValue());
        var row = new StringBuilder(owner).append('\t').append(name).append('\t').append(descriptor);
        if (method.code().isEmpty()) {
            emitGoal(row.append("\tCONTROL_FLOW"));
            return;
        }
        var code = method.code().orElseThrow();
        int header = row.length();
        boolean straight = code.exceptionHandlers().isEmpty();
        boolean returned = false;
        for (var element : code) {
            if (!(element instanceof Instruction op)) continue;
            if (returned || !straight) {
                straight = false;
                break;
            }
            switch (op.opcode().kind()) {
                case BRANCH, LOOKUP_SWITCH, TABLE_SWITCH, DISCONTINUED_JSR, DISCONTINUED_RET, THROW_EXCEPTION -> straight = false;
                case RETURN -> returned = op.opcode() == java.lang.classfile.Opcode.RETURN
                        || scalar && (op.opcode() == java.lang.classfile.Opcode.IRETURN
                            || typed && op.opcode() == java.lang.classfile.Opcode.FRETURN)
                        || reference && op.opcode() == java.lang.classfile.Opcode.ARETURN;
                default -> {}
            }
            if (!straight) break;
            row.append('\t').append(switch (op) {
                case ConstantInstruction c when c.constantValue() instanceof Double d && Double.isFinite(d) -> "DOUBLE " + d;
                case ConstantInstruction c when c.constantValue() instanceof ClassDesc type -> "CLASS " + symbol(type.descriptorString());
                case NewReferenceArrayInstruction array -> "ANEWARRAY " + symbol(array.componentType().asInternalName());
                default -> describe(op, typed);
            });
            if (row.length() > 4 * 1024 * 1024) throw new IOException("Oversized method");
        }
        if (!straight || !returned) {
            row.setLength(header);
            row.append("\tCONTROL_FLOW");
        }
        emitGoal(row);
    }

    static void declarations(java.lang.classfile.ClassModel model, String owner, boolean voices, boolean ai,
                             boolean entities) throws IOException {
        boolean eggs = false;
        if (ai && !entities) {
            String parent = model.superclass().map(c -> symbol(c.asInternalName())).orElse("?");
            emitGoal(new StringBuilder(owner).append("\t<parent>\t").append(parent));
        }
        if (entities) {
            // A subclass may inherit pose-dependent geometry from a modded parent.
            String parent = model.superclass().map(c -> symbol(c.asInternalName())).orElse("?");
            var lineage = new StringBuilder(owner).append("\t<parent>\t").append(parent);
            for (var method : model.methods()) {
                if (method.flags().has(java.lang.reflect.AccessFlag.STATIC)) continue;
                var descriptor = method.methodType();
                String name = symbol(method.methodName().stringValue());
                if (descriptor.equalsString("(Lnet/minecraft/world/entity/Pose;)Lnet/minecraft/world/entity/EntityDimensions;")
                        || descriptor.equalsString("(Lnet/minecraft/world/entity/Pose;Lnet/minecraft/world/entity/EntityDimensions;)F")
                        || (descriptor.equalsString("()F") && (name.equals("getScale") || name.equals("m_6134_")
                            || name.equals("getAgeScale"))))
                    lineage.append("\tGEOMETRY ").append(name);
            }
            emitGoal(lineage);
            for (var entry : model.constantPool()) {
                if (entry instanceof java.lang.classfile.constantpool.ClassEntry type
                        && type.asInternalName().endsWith("SpawnEggItem")) {
                    eggs = true;
                    break;
                }
            }
        }
        var tagFields = new java.util.TreeMap<String, String>();
        for (var field : model.fields()) {
            if (!field.flags().has(java.lang.reflect.AccessFlag.STATIC) || !field.flags().has(java.lang.reflect.AccessFlag.FINAL))
                continue;
            String type = field.fieldType().stringValue();
            String fieldName = symbol(field.fieldName().stringValue());
            if (ai && (type.equals(TAG_KEY) || type.equals(INGREDIENT)) && !fieldName.equals("?"))
                tagFields.put(fieldName, type);
            if (entities && (type.equals(SUPPLIER) || type.equals(ARCH + "RegistrySupplier;"))
                    || type.equals("Lnet/minecraftforge/registries/RegistryObject;")
                    || type.equals("Lnet/neoforged/neoforge/registries/DeferredHolder;"))
                emitGoal(new StringBuilder(owner).append("\t<holder>\t").append(fieldName));
            if (ai && (type.equals("Lnet/minecraftforge/registries/DeferredRegister;")
                    || (entities && (type.equals("Lnet/neoforged/neoforge/registries/DeferredRegister$Items;")
                        || type.equals(ARCH + "DeferredRegister;")))
                    || type.equals("Lnet/neoforged/neoforge/registries/DeferredRegister;")))
                emitGoal(new StringBuilder(owner).append("\t<register>\t").append(fieldName));
        }
        for (var method : model.methods()) {
            String name = symbol(method.methodName().stringValue());
            String descriptor = symbol(method.methodType().stringValue());
            if (!tagFields.isEmpty() && !name.equals("<clinit>") && method.code().isPresent()) {
                for (var element : method.code().get()) {
                    if (element instanceof FieldInstruction field && field.opcode() == java.lang.classfile.Opcode.PUTSTATIC
                            && field.owner().asInternalName().equals(owner))
                        tagFields.remove(field.name().stringValue(), field.type().stringValue());
                }
            }
            if (ai && ((descriptor.equals("()Z") && (name.equals("isTame") || name.equals("m_21824_")))
                    || (descriptor.equals("(Lnet/minecraft/world/entity/player/Player;)V")
                        && (name.equals("tame") || name.equals("m_21828_"))))) {
                emitGoal(new StringBuilder(owner).append("\t<tameOverride>\t").append(name));
            }
            if (entities && (descriptor.endsWith("/event/entity/SpawnPlacementRegisterEvent;)V")
                    || descriptor.endsWith("/event/entity/RegisterSpawnPlacementsEvent;)V")
                    || descriptor.startsWith("(" + ENTITY + ";Lnet/minecraft/world/level/")
                        && descriptor.endsWith("Lnet/minecraft/core/BlockPos;Lnet/minecraft/util/RandomSource;)Z"))) {
                tableMethod(owner, method, name, descriptor);
                continue;
            }
            if (method.flags().has(java.lang.reflect.AccessFlag.STATIC)) {
                // Keep exact local slots and lambda captures through the multi-argument egg helper.
                if (entities && (descriptor.equals("(Ljava/lang/String;" + EGG_ARGS + ")" + SUPPLIER)
                        || descriptor.equals("(" + EGG_ARGS + ")Lnet/minecraft/world/item/SpawnEggItem;")
                        || descriptor.equals("(Ljava/lang/String;" + SUPPLIER + ")" + SUPPLIER))) {
                    tableMethod(owner, method, name, descriptor);
                    continue;
                }
                if (eggs && !name.equals("<clinit>") && descriptor.equals("()V") && method.code().isPresent()) {
                    registrationCode(owner, name, descriptor, method.code().orElseThrow(), false, java.util.Set.of(), true);
                    continue;
                }
                if (name.equals("<clinit>")
                        || (ai && descriptor.equals("(Ljava/lang/String;)" + TAG_KEY))
                        || (eggs && (descriptor.equals("()Lnet/minecraft/world/item/Item;")
                            || descriptor.equals("()Lnet/minecraft/world/item/SpawnEggItem;")
                            || descriptor.equals("()Lnet/minecraftforge/common/ForgeSpawnEggItem;")
                            || descriptor.startsWith("(Ljava/lang/String;Lnet/minecraftforge/registries/RegistryObject;II")
                            || descriptor.startsWith("(Lnet/minecraftforge/registries/RegistryObject;II)")))
                        || (entities && (descriptor.equals("()" + ENTITY + ";")
                            || descriptor.equals("(" + ENTITY + "$Builder;Ljava/lang/String;)" + ENTITY + ";")
                            || descriptor.equals("()" + ATTRIBUTE_BUILDER)
                            || descriptor.equals("(Ljava/util/function/BiConsumer;)V")
                            || descriptor.endsWith("/event/entity/EntityAttributeCreationEvent;" + ENTITY + ";" + ATTRIBUTE_BUILDER + ")V")
                            || descriptor.endsWith("/event/entity/EntityAttributeCreationEvent;)V")))
                        || (ai && descriptor.startsWith("(Ljava/lang/String;Ljava/util/function/Supplier;")
                            && (descriptor.endsWith(")Lnet/minecraftforge/registries/RegistryObject;")
                                || descriptor.endsWith(")Lnet/neoforged/neoforge/registries/DeferredHolder;")))
                        || (voices && (descriptor.equals("(Ljava/lang/String;)Lnet/minecraftforge/registries/RegistryObject;")
                            || descriptor.equals("(Ljava/lang/String;)Lnet/neoforged/neoforge/registries/DeferredHolder;")
                            || descriptor.equals("(Ljava/lang/String;)Lnet/minecraft/sounds/SoundEvent;"))))
                    straightMethod(owner, method, false, true, true);
            } else if (ai && ((descriptor.equals(ITEM_FOOD) && (name.equals("isFood") || name.equals("m_6898_")))
                    || ((name.equals("usePlayerItem") || name.equals("m_142075_"))
                        && descriptor.equals("(Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/InteractionHand;Lnet/minecraft/world/item/ItemStack;)V"))
                    || (descriptor.equals(INTERACT) && (name.equals("mobInteract") || name.equals("m_6071_"))))) {
                // Food alternatives and taming actions short-circuit. Keep the exact jump targets.
                tableMethod(owner, method, name, descriptor);
            } else if (ai && descriptor.equals(ITEM_FOOD) && name.equals("canTargetItem")) {
                straightMethod(owner, method, true, false, true);
            } else if (ai && name.equals("onGetItem")
                    && descriptor.equals("(Lnet/minecraft/world/entity/item/ItemEntity;)V")) {
                straightMethod(owner, method, false, false, true);
            } else if (voices && switch (name) {
                case "getAmbientSound", "getHurtSound", "getDeathSound", "getSoundVolume",
                     "m_7515_", "m_7975_", "m_5592_", "m_6121_" -> true;
                default -> false;
            }) {
                straightMethod(owner, method, true, true, true);
            }
        }
        for (var entry : tagFields.entrySet()) {
            String marker = entry.getValue().equals(TAG_KEY) ? "<tag>" : "<ingredient>";
            emitGoal(new StringBuilder(owner).append('\t').append(marker).append('\t').append(entry.getKey()));
        }
    }

    static boolean localConfigBuilder(String descriptor) {
        return descriptor.equals("(Lnet/neoforged/neoforge/common/ModConfigSpec$Builder;)V")
                || descriptor.equals("(Lnet/minecraftforge/common/ForgeConfigSpec$Builder;)V");
    }

    static boolean localConfigField(String descriptor) {
        for (String spec : List.of("Lnet/neoforged/neoforge/common/ModConfigSpec",
                                   "Lnet/minecraftforge/common/ForgeConfigSpec")) {
            if (Set.of(spec + ";", spec + "$BooleanValue;", spec + "$IntValue;",
                       spec + "$DoubleValue;", spec + "$ConfigValue;", spec + "$EnumValue;").contains(descriptor))
                return true;
        }
        return false;
    }

    static boolean localConfigConsumer(String descriptor) {
        return (descriptor.startsWith("(Lnet/neoforged/neoforge/common/ModConfigSpec$Builder;")
                || descriptor.startsWith("(Lnet/minecraftforge/common/ForgeConfigSpec$Builder;"))
                && descriptor.contains(")L") && descriptor.endsWith(";");
    }

    static void localConfigBuilders(java.lang.classfile.ClassModel model, String owner) throws IOException {
        var fields = new StringBuilder(owner).append("\t<local-config-fields>\t-");
        boolean root = false;
        for (var field : model.fields()) {
            String descriptor = field.fieldType().stringValue();
            if (!field.flags().has(java.lang.reflect.AccessFlag.STATIC) || !localConfigField(descriptor)) continue;
            boolean isFinal = field.flags().has(java.lang.reflect.AccessFlag.FINAL);
            root |= isFinal && descriptor.indexOf('$') == -1;
            fields.append(isFinal ? "\tSTATIC " : "\tMUTABLE_STATIC ")
                    .append(symbol(field.fieldName().stringValue())).append(' ').append(symbol(descriptor));
            if (fields.length() > 4 * 1024 * 1024) throw new IOException("Oversized local config field table");
        }
        if (fields.indexOf("STATIC ") != -1) emitGoal(fields);
        var sites = new StringBuilder(owner).append("\t<local-config-calls>\t-");
        int header = sites.length();
        for (var method : model.methods()) {
            String descriptor = method.methodType().stringValue();
            String name = symbol(method.methodName().stringValue());
            var flags = method.flags();
            if ((root && name.equals("<clinit>")) || (flags.has(java.lang.reflect.AccessFlag.STATIC)
                    && ((flags.has(java.lang.reflect.AccessFlag.PRIVATE) && localConfigBuilder(descriptor))
                        || localConfigConsumer(descriptor)))) {
                tableMethod(owner, method, name, symbol(descriptor), true);
            }
            if (method.code().isEmpty()) continue;
            for (var element : method.code().get()) {
                if (element instanceof InvokeInstruction call && localConfigBuilder(call.type().stringValue())) {
                    sites.append("\tCALL ").append(symbol(call.owner().asInternalName())).append(' ')
                            .append(symbol(call.name().stringValue())).append(' ')
                            .append(symbol(call.type().stringValue()));
                }
                if (sites.length() > 4 * 1024 * 1024) throw new IOException("Oversized local config call table");
            }
        }
        for (var entry : model.constantPool()) {
            if (entry instanceof java.lang.classfile.constantpool.MethodHandleEntry handle) {
                var ref = handle.reference();
                if (localConfigBuilder(ref.type().stringValue())) {
                    sites.append("\tHANDLE ").append(symbol(ref.owner().asInternalName())).append(' ')
                            .append(symbol(ref.name().stringValue())).append(' ')
                            .append(symbol(ref.type().stringValue()));
                }
            }
            if (sites.length() > 4 * 1024 * 1024) throw new IOException("Oversized local config call table");
        }
        if (sites.length() != header) emitGoal(sites);
    }

    // The independent table views are pure inspection of the same parsed
    // class. Share that model only for an explicitly bounded multi-view request.
    static final Set<String> INDEX_VIEWS = Set.of("--tables", "--typed-tables",
            "--factory-services", "--factory-receivers", "--settings-facades");

    static void read(byte[] bytes, String mode, boolean privateMembers, MessageDigest sourceDigests) throws IOException {
        readModel(ClassFile.of().parse(bytes), bytes, mode, privateMembers, sourceDigests);
    }

    static void readModel(java.lang.classfile.ClassModel model, byte[] bytes, String mode,
                          boolean privateMembers, MessageDigest sourceDigests) throws IOException {
        String owner = symbol(model.thisClass().asInternalName());
        if (owner.equals("?")) {
            if (mode.equals("--settings") || mode.startsWith("--config-"))
                throw new IOException("Unsupported settings class name");
            return;
        }
        if (sourceDigests != null) {
            emitGoal(new StringBuilder(owner).append("\t<source-frame>\t-\tSHA256 ")
                    .append(HexFormat.of().formatHex(sourceDigests.digest(bytes))));
        }
        if (mode.equals("--config-local-builders")) {
            localConfigBuilders(model, owner);
            return;
        }
        if (mode.equals("--config-static-spec")) {
            if (model.fields().stream().noneMatch(f -> f.flags().has(java.lang.reflect.AccessFlag.STATIC)
                    && f.flags().has(java.lang.reflect.AccessFlag.FINAL)
                    && f.fieldType().stringValue().endsWith("$Builder;"))) return;
            var fields = new StringBuilder(owner).append("\t<static-config-fields>\t-");
            for (var field : model.fields()) {
                if (!field.flags().has(java.lang.reflect.AccessFlag.STATIC)) continue;
                fields.append(field.flags().has(java.lang.reflect.AccessFlag.FINAL)
                        ? "\tSTATIC " : "\tMUTABLE_STATIC ")
                        .append(symbol(field.fieldName().stringValue())).append(' ')
                        .append(symbol(field.fieldType().stringValue()));
                if (fields.length() > 4 * 1024 * 1024) throw new IOException("Oversized static config field table");
            }
            emitGoal(fields);
            for (var method : model.methods()) {
                if (method.methodName().equalsString("<clinit>")) {
                    tableMethod(owner, method, "<clinit>", symbol(method.methodType().stringValue()), true);
                } else if (method.flags().has(java.lang.reflect.AccessFlag.STATIC)
                        && method.flags().has(java.lang.reflect.AccessFlag.PRIVATE)
                        && Set.of("()V", "()Ljava/lang/String;", "(Ljava/lang/Object;)Z")
                              .contains(method.methodType().stringValue())) {
                    tableMethod(owner, method, symbol(method.methodName().stringValue()),
                            symbol(method.methodType().stringValue()), true);
                }
            }
            // A private static helper can be called by a nestmate or retained as a
            // method handle. Only emit closed direct-call evidence for a top-level class.
            if (model.findAttribute(java.lang.classfile.Attributes.nestHost()).isEmpty()
                    && model.findAttribute(java.lang.classfile.Attributes.nestMembers()).isEmpty()) {
                var sites = new StringBuilder(owner).append("\t<config-static-calls>\t-");
                for (var method : model.methods()) {
                    if (method.code().isEmpty()) continue;
                    for (var element : method.code().get()) {
                        if (element instanceof InvokeInstruction call
                                && call.owner().asInternalName().equals(owner)
                                && call.type().equalsString("()V")) {
                            sites.append("\tCALL ").append(symbol(call.name().stringValue()));
                        }
                        if (sites.length() > 4 * 1024 * 1024) throw new IOException("Oversized static config calls");
                    }
                }
                for (var entry : model.constantPool()) {
                    if (entry instanceof java.lang.classfile.constantpool.MethodHandleEntry handle) {
                        var ref = handle.reference();
                        if (ref.owner().asInternalName().equals(owner) && ref.type().equalsString("()V")) {
                            sites.append("\tHANDLE ").append(symbol(ref.name().stringValue()));
                        }
                    }
                    if (sites.length() > 4 * 1024 * 1024) throw new IOException("Oversized static config calls");
                }
                emitGoal(sites);
            }
            return;
        }
        if (mode.equals("--config-fields")) {
            annotatedSettings(model, owner);
            return;
        }
        if (mode.equals("--config-writes")) {
            settingWrites(model, owner, true);
            return;
        }
        if (mode.equals("--plain-properties")) {
            if (!model.flags().has(java.lang.reflect.AccessFlag.PUBLIC)) return;
            for (var method : model.methods()) {
                var access = method.flags();
                if (!access.has(java.lang.reflect.AccessFlag.PUBLIC) || !access.has(java.lang.reflect.AccessFlag.STATIC)
                        || !method.methodType().equalsString("()Lnet/minecraft/world/item/Item$Properties;")) continue;
                String name = symbol(method.methodName().stringValue());
                if (!name.equals("?")) tableMethod(owner, method, name, method.methodType().stringValue());
            }
            return;
        }
        if (mode.equals("--enum-switch-init")) {
            if (!model.flags().has(java.lang.reflect.AccessFlag.SYNTHETIC)) return;
            for (var method : model.methods()) {
                if (method.methodName().equalsString("<clinit>") && method.methodType().equalsString("()V")) {
                    tableMethod(owner, method, "<enum-switch-init>", "()V", false, true, false);
                }
            }
            return;
        }
        if (mode.equals("--guarded-item-use")) {
            for (var method : model.methods()) {
                if (!method.methodName().equalsString("use")
                        || !method.methodType().equalsString(
                                "(Lnet/minecraft/world/level/Level;Lnet/minecraft/world/entity/player/Player;"
                                + "Lnet/minecraft/world/InteractionHand;)Lnet/minecraft/world/InteractionResultHolder;")) continue;
                tableMethod(owner, method, "use", method.methodType().stringValue(), true);
            }
            return;
        }
        if (mode.equals("--final-field-tables")) {
            tables(model, owner, false, false, false, false);
            // Registration identity must be an actual final field, not merely
            // a unique observed write in a potentially opaque initializer.
            for (var field : model.fields()) {
                if (!field.flags().has(java.lang.reflect.AccessFlag.STATIC)
                        || !field.flags().has(java.lang.reflect.AccessFlag.FINAL)) continue;
                String fieldName = symbol(field.fieldName().stringValue());
                String descriptor = symbol(field.fieldType().stringValue());
                if (!fieldName.equals("?") && !descriptor.equals("?"))
                    emitGoal(new StringBuilder(owner).append("\t<static-final>\t").append(fieldName)
                            .append("\tFIELD ").append(descriptor));
            }
            return;
        }
        if (mode.equals("--tables") || mode.equals("--typed-tables") || mode.equals("--device-slots") || mode.equals("--settings")) {
            tables(model, owner, mode.equals("--settings"), privateMembers, mode.equals("--device-slots"), mode.equals("--typed-tables"));
            return;
        }
        if (mode.equals("--factory-receivers")) {
            receiverSites(model, owner);
            return;
        }
        if (mode.equals("--factory-variants")) {
            variantSites(model, owner);
            return;
        }
        if (mode.equals("--factory-services")) {
            serviceFactorySites(model, owner);
            return;
        }
        if (mode.equals("--settings-facades")) {
            settingsFacadeDeclarations(model, owner);
            return;
        }
        boolean voices = mode.equals("--mob-sounds") || mode.equals("--behavior");
        boolean ai = mode.equals("--goals") || mode.equals("--behavior");
        boolean entities = mode.equals("--entities") || mode.equals("--behavior");
        if (voices || ai || entities) {
            declarations(model, owner, voices, ai || entities, entities);
            if (ai) goals(model, owner, entities);
            return;
        }
        // Keep every override for a direct crop subclass, including methods that
        // cannot be reduced to a straight line. An unknown override needs review.
        if (model.superclass().map(c -> c.asInternalName().equals("net/minecraft/world/level/block/CropBlock"))
                .orElse(false)) {
            emitGoal(new StringBuilder(owner).append("\t<crop>\tdirect"));
            for (var method : model.methods()) straightMethod(owner, method, true, true, true);
            return;
        }
        var finalBlocks = new HashSet<String>();
        var strengths = new java.util.TreeSet<String>();
        var builders = new java.util.TreeMap<String, Integer>();
        for (var field : model.fields()) {
            if (field.flags().has(java.lang.reflect.AccessFlag.STATIC) && field.fieldType().equalsString("F")
                    && !field.flags().has(java.lang.reflect.AccessFlag.VOLATILE)) {
                strengths.add(field.fieldName().stringValue());
            }
            if (!field.flags().has(java.lang.reflect.AccessFlag.FINAL)
                    || !field.flags().has(java.lang.reflect.AccessFlag.STATIC)) continue;
            if (field.fieldType().equalsString(DEFERRED_BLOCK)) {
                finalBlocks.add(field.fieldName().stringValue());
            } else if (field.fieldType().equalsString(MATERIAL) && !symbol(field.fieldName().stringValue()).equals("?")) {
                builders.put(field.fieldName().stringValue(), 0);
            } else if ((field.fieldType().equalsString(LOCATION) || field.fieldType().equalsString(PUZZLES)
                    || field.fieldType().equalsString("Lnet/minecraft/core/Holder;")
                    || field.fieldType().equalsString("Ljava/util/function/Supplier;")
                    || field.fieldType().equalsString("Lnet/neoforged/neoforge/registries/DeferredItem;")
                    || field.fieldType().equalsString("Lnet/minecraftforge/registries/DeferredRegister;")
                    || field.fieldType().stringValue().startsWith("Lnet/neoforged/neoforge/registries/DeferredRegister"))
                    && !symbol(field.fieldName().stringValue()).equals("?")) {
                emitGoal(new StringBuilder(owner).append("\t<constant>\t").append(field.fieldName().stringValue()));
            }
        }
        if (!strengths.isEmpty() || !builders.isEmpty()) {
            // Some registries set a default strength once without declaring it final.
            // Check all writer methods in the owner, including unindexed ones.
            var assigned = new HashSet<String>();
            for (var method : model.methods()) {
                if (method.code().isEmpty()) continue;
                for (var element : method.code().get()) {
                    if (!(element instanceof FieldInstruction f) || !f.owner().asInternalName().equals(owner)) continue;
                    if (f.opcode() == java.lang.classfile.Opcode.GETSTATIC && f.type().equalsString(MATERIAL)) {
                        builders.computeIfPresent(f.name().stringValue(), (name, reads) -> reads + 1);
                    }
                    if (f.opcode() == java.lang.classfile.Opcode.PUTSTATIC && f.type().equalsString("F")
                            && (!method.methodName().equalsString("<clinit>") || !assigned.add(f.name().stringValue()))) {
                        strengths.remove(f.name().stringValue());
                    }
                }
            }
            strengths.retainAll(assigned);
            for (var field : builders.entrySet()) {
                emitGoal(new StringBuilder(owner).append("\t<builder>\t").append(field.getKey())
                        .append("\tREADS ").append(field.getValue()));
            }
            for (var field : strengths) {
                if (!symbol(field).equals("?"))
                    emitGoal(new StringBuilder(owner).append("\t<strength>\t").append(field));
            }
        }
        for (var method : model.methods()) {
            if (method.code().isEmpty()) continue;
            String name = symbol(method.methodName().stringValue());
            String type = symbol(method.methodType().stringValue());
            if (name.equals("?") || type.equals("?")) continue;
            if (name.equals("<init>") && type.contains(MATERIAL)) {
                straightMethod(owner, method, false, false, false);
            }
            if (!method.flags().has(java.lang.reflect.AccessFlag.STATIC)) continue;
            boolean blockItem = type.startsWith("(" + DEFERRED_BLOCK + ")")
                    && (type.endsWith("/BlockItem;") || type.endsWith("/Item;"));
            boolean propertiesHelper = mode.equals("--factory-strength") && type.equals(
                    "()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;");
            if (!propertiesHelper && !name.equals("<clinit>") && !type.endsWith("/Item;") && !type.endsWith("/Item$Properties;")
                    && !type.endsWith("/FoodProperties;") && !type.endsWith("/MobEffectInstance;")
                    && !type.endsWith("/Block;")
                    && !type.endsWith("/RotatedPillarBlock;") && !type.endsWith("/WallBlock;")
                    && !type.endsWith("/StairBlock;") && !type.endsWith("/SlabBlock;")
                    && !type.endsWith("/CreateRegistrate;") && !type.endsWith("/ItemEntry;")
                    && !type.equals(DISPATCH) && !type.equals(LIGHT) && !type.startsWith("(" + FORGE_HOLDER + ")")
                    && !type.equals("(Ljava/lang/String;)" + LOCATION)
                    && !type.startsWith("(" + LOCATION + "Ljava/util/function/Supplier;")
                    && !type.startsWith("(Ljava/lang/String;Ljava/util/function/Supplier;")
                    && !type.startsWith("(" + DEFERRED_BLOCK + ")")
                    && !type.startsWith("(" + DEFERRED_BLOCK + "[L")) continue;
            CodeModel code = method.code().orElseThrow();
            registrationCode(owner, name, type, code, blockItem, finalBlocks, false);
        }
    }

    static void registrationCode(String owner, String name, String type, CodeModel code, boolean blockItem,
                                 java.util.Set<String> finalBlocks, boolean eggGroup) throws IOException {
        boolean allowPrefix = eggGroup || name.equals("<clinit>");
        boolean dispatch = type.equals(DISPATCH);
        if (!code.exceptionHandlers().isEmpty()) return;
        // Some registries end in a loop. Only keep the unconditional prefix,
        // stopping before both the first jump and any target of a back edge.
        var targets = new HashSet<Label>();
        var indices = new HashMap<Label, Integer>();
        if (allowPrefix || blockItem || dispatch) {
            int index = 0;
            for (var element : code) {
                if (blockItem || dispatch) {
                    if (element instanceof LabelTarget label) indices.put(label.label(), index);
                    if (element instanceof Instruction) ++index;
                } else if (element instanceof BranchInstruction b) targets.add(b.target());
            }
        }
        var line = new StringBuilder(owner).append('\t').append(name).append('\t').append(type);
        boolean straight = true;
        boolean prefix = true;
        for (var element : code) {
            if (element instanceof LabelTarget label && targets.contains(label.label())) prefix = false;
            if (!(element instanceof Instruction op)) continue;
            switch (op.opcode().kind()) {
                case BRANCH -> {
                    if (!blockItem) {
                        prefix = false;
                        if (!allowPrefix) straight = false;
                    }
                }
                case LOOKUP_SWITCH, TABLE_SWITCH -> {
                    if (!dispatch) straight = false;
                }
                case DISCONTINUED_JSR, DISCONTINUED_RET, THROW_EXCEPTION -> straight = false;
                default -> {}
            }
            if (!prefix || !straight) continue;
            if (op instanceof FieldInstruction f && name.equals("<clinit>")
                    && f.opcode() == java.lang.classfile.Opcode.PUTSTATIC && f.type().equalsString(DEFERRED_BLOCK)
                    && (!f.owner().asInternalName().equals(owner) || !finalBlocks.contains(f.name().stringValue()))) {
                line.append("\t?");
                continue;
            }
            if (op instanceof TableSwitchInstruction table) {
                emitSwitch(line, "SWITCH", indices, table.defaultTarget(), table.cases());
            } else if (op instanceof LookupSwitchInstruction lookup) {
                emitSwitch(line, "SWITCH", indices, lookup.defaultTarget(), lookup.cases());
            } else {
                line.append('\t').append(describe(op, eggGroup));
            }
            if (blockItem && op instanceof BranchInstruction branch) {
                line.append(' ').append(indices.getOrDefault(branch.target(), -1));
            }
            if (!blockItem && !dispatch && op.opcode().kind() == java.lang.classfile.Opcode.Kind.RETURN) prefix = false;
            if (line.length() > 4 * 1024 * 1024) throw new IOException("Oversized method");
        }
        if (straight) emitGoal(line);
    }

    static void emitSwitch(StringBuilder line, String name, HashMap<Label, Integer> indices, Label fallback,
                           java.util.List<SwitchCase> cases) {
        if (cases.size() > 256) {
            line.append("\t?");
            return;
        }
        line.append('\t').append(name).append(' ').append(indices.getOrDefault(fallback, -1));
        for (var row : cases) {
            line.append(' ').append(row.caseValue()).append(' ').append(indices.getOrDefault(row.target(), -1));
        }
    }

    // Only index declarations and the initialization methods. Do not execute a
    // class initializer or treat the current value of a mutable field as its default.
    static void annotatedSettings(java.lang.classfile.ClassModel model, String owner) throws IOException {
        String configName = "-";
        if (model.flags().has(java.lang.reflect.AccessFlag.PUBLIC)
                && !model.flags().has(java.lang.reflect.AccessFlag.ABSTRACT)
                && model.superclass().map(c -> c.asInternalName().equals("java/lang/Object")).orElse(false)
                && model.interfaces().stream().anyMatch(c -> c.asInternalName().equals("me/shedaniel/autoconfig/ConfigData"))) {
            var annotations = model.findAttribute(java.lang.classfile.Attributes.runtimeVisibleAnnotations()).stream()
                    .flatMap(a -> a.annotations().stream())
                    .filter(a -> a.className().equalsString("Lme/shedaniel/autoconfig/annotation/Config;")).toList();
            if (annotations.size() == 1 && annotations.getFirst().elements().size() == 1) {
                var element = annotations.getFirst().elements().getFirst();
                if (element.name().equalsString("name")
                        && element.value() instanceof java.lang.classfile.AnnotationValue.OfString text
                        && text.stringValue().matches("[a-zA-Z0-9_][a-zA-Z0-9_./-]{0,127}"))
                    configName = text.stringValue();
            }
        }
        var fields = new StringBuilder(owner).append("\t<config>\t").append(configName);
        var ui = new StringBuilder(owner).append("\t<auto-config-ui>\t-");
        int uiStart = ui.length();
        for (var field : model.fields()) {
            var flags = field.flags();
            if (flags.has(java.lang.reflect.AccessFlag.FINAL)) continue;
            if (!configName.equals("-")) {
                if (flags.has(java.lang.reflect.AccessFlag.PUBLIC) && !flags.has(java.lang.reflect.AccessFlag.STATIC)
                        && !flags.has(java.lang.reflect.AccessFlag.TRANSIENT) && !flags.has(java.lang.reflect.AccessFlag.SYNTHETIC)) {
                    fields.append("\tINSTANCE ").append(symbol(field.fieldName().stringValue())).append(' ')
                            .append(symbol(field.fieldType().stringValue())).append(" AUTO_CONFIG");
                    if (fields.length() > 4 * 1024 * 1024) throw new IOException("Oversized config fields");
                    autoConfigUi(field, ui);
                }
                continue;
            }
            var metadata = field.findAttribute(java.lang.classfile.Attributes.runtimeVisibleAnnotations());
            if (metadata.isEmpty()) continue;
            for (var annotation : metadata.get().annotations()) {
                String type = annotation.className().stringValue();
                if (!type.endsWith("/Config;")) continue;
                fields.append(field.flags().has(java.lang.reflect.AccessFlag.STATIC) ? "\tSTATIC " : "\tINSTANCE ")
                        .append(symbol(field.fieldName().stringValue())).append(' ')
                        .append(symbol(field.fieldType().stringValue())).append(' ').append(symbol(type));
                if (fields.length() > 4 * 1024 * 1024) throw new IOException("Oversized config fields");
            }
        }
        emitGoal(fields);
        if (ui.length() != uiStart) emitGoal(ui);
        for (var method : model.methods()) {
            var name = method.methodName().stringValue();
            if (name.equals("<init>") || name.equals("<clinit>"))
                tableMethod(owner, method, name, symbol(method.methodType().stringValue()), true);
        }
    }


    // Only explicit annotation metadata on an already indexed AutoConfig int field.
    // Neither the annotation's default elements nor the loader's UI behavior are inferred.
    static void autoConfigUi(java.lang.classfile.FieldModel field, StringBuilder rows) throws IOException {
        if (!field.fieldType().equalsString("I")) return;
        String name = symbol(field.fieldName().stringValue());
        if (name.equals("?")) return;
        var annotations = field.findAttribute(java.lang.classfile.Attributes.runtimeVisibleAnnotations()).stream()
                .flatMap(a -> a.annotations().stream()).toList();
        var bounds = annotations.stream().filter(a -> a.className().equalsString(
                "Lme/shedaniel/autoconfig/annotation/ConfigEntry$BoundedDiscrete;")).toList();
        if (bounds.size() != 1 || bounds.getFirst().elements().size() != 2) return;
        Long min = null, max = null;
        for (var element : bounds.getFirst().elements()) {
            if (!(element.value() instanceof java.lang.classfile.AnnotationValue.OfLong number)) return;
            if (element.name().equalsString("min") && min == null) min = number.longValue();
            else if (element.name().equalsString("max") && max == null) max = number.longValue();
            else return;
        }
        if (min == null || max == null || min < Integer.MIN_VALUE || max > Integer.MAX_VALUE || min > max) return;
        var categories = annotations.stream().filter(a -> a.className().equalsString(
                "Lme/shedaniel/autoconfig/annotation/ConfigEntry$Category;")).toList();
        String category = null;
        if (!categories.isEmpty()) {
            if (categories.size() != 1 || categories.getFirst().elements().size() != 1) return;
            var element = categories.getFirst().elements().getFirst();
            if (!element.name().equalsString("value")
                    || !(element.value() instanceof java.lang.classfile.AnnotationValue.OfString text)
                    || !text.stringValue().matches("[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,127}")) return;
            category = text.stringValue();
        }
        rows.append('\t').append(name).append(" I ").append(min).append(' ').append(max);
        if (category != null) rows.append(' ').append(category);
        if (rows.length() > 4 * 1024 * 1024) throw new IOException("Oversized config UI metadata");
    }

    // Count writes even in helpers, other constructors and methods with exception handlers.
    // A constant-pool setter can write a field without emitting PUTFIELD in this class.
    static void settingWrites(java.lang.classfile.ClassModel model, String owner, boolean statics) throws IOException {
        var writes = new StringBuilder(owner).append("\t<writes>\t-");
        for (var method : model.methods()) {
            if (method.code().isEmpty()) continue;
            for (var element : method.code().get()) {
                if (element instanceof FieldInstruction field
                        && (field.opcode() == java.lang.classfile.Opcode.PUTFIELD
                        || statics && field.opcode() == java.lang.classfile.Opcode.PUTSTATIC)) {
                    writes.append('\t').append(describe(field, true));
                    if (writes.length() > 4 * 1024 * 1024) throw new IOException("Oversized settings writes");
                }
            }
        }
        for (var entry : model.constantPool()) {
            if (entry instanceof java.lang.classfile.constantpool.MethodHandleEntry handle
                    && (handle.kind() == java.lang.invoke.MethodHandleInfo.REF_putField
                    || statics && handle.kind() == java.lang.invoke.MethodHandleInfo.REF_putStatic)) {
                var ref = handle.reference();
                writes.append("\tSETTER ").append(symbol(ref.owner().asInternalName())).append(' ')
                        .append(symbol(ref.name().stringValue())).append(' ').append(symbol(ref.type().stringValue()));
                if (writes.length() > 4 * 1024 * 1024) throw new IOException("Oversized settings writes");
            }
        }
        emitGoal(writes);
    }

    // Erasure alone cannot distinguish an empty List<Integer> from List<String>.
    static boolean stringListSetting(java.lang.classfile.FieldModel field) {
        var type = field.fieldType().stringValue();
        if (!type.endsWith("$ConfigValue;")) return false;
        var signature = field.findAttribute(java.lang.classfile.Attributes.signature())
                .map(a -> a.signature().stringValue()).orElse("");
        var prefix = type.substring(0, type.length() - 1) + "<Ljava/util/List<";
        return signature.equals(prefix + "Ljava/lang/String;>;>;")
                || signature.equals(prefix + "+Ljava/lang/String;>;>;");
    }

    // A separate index for finite registry tables. Never expose branches as
    // straight-line facts to the ordinary constructor readers.
    static void tables(java.lang.classfile.ClassModel model, String owner, boolean settings,
                       boolean privateMembers, boolean intArrays, boolean typedTests) throws IOException {
        var info = new StringBuilder(owner).append("\t<type>\t")
                .append(model.superclass().map(t -> symbol(t.asInternalName())).orElse("?"));
        for (var type : model.interfaces()) info.append("\tIMPLEMENTS ").append(symbol(type.asInternalName()));
        var metadata = model.findAttribute(java.lang.classfile.Attributes.runtimeVisibleAnnotations());
        if (metadata.isPresent()) {
            for (var annotation : metadata.get().annotations()) {
                if (!annotation.className().equalsString("Lnet/neoforged/fml/common/Mod;")
                        || annotation.elements().size() != 1) continue;
                var entry = annotation.elements().getFirst();
                if (entry.name().equalsString("value")
                        && entry.value() instanceof java.lang.classfile.AnnotationValue.OfString text)
                    info.append("\tMOD ").append(symbol(text.stringValue()));
            }
        }
        emitGoal(info);
        var fields = new StringBuilder(owner).append("\t<fields>\t-");
        var mutableProps = new StringBuilder();
        boolean stringLists = false;
        for (var field : model.fields()) {
            boolean isStatic = field.flags().has(java.lang.reflect.AccessFlag.STATIC);
            boolean isFinal = field.flags().has(java.lang.reflect.AccessFlag.FINAL);
            if (!isFinal && field.fieldType().stringValue().startsWith("Lnet/minecraft/world/level/block/state/properties/")) {
                mutableProps.append("\tMUTABLE ").append(symbol(field.fieldName().stringValue())).append(' ')
                        .append(symbol(field.fieldType().stringValue()));
                if (mutableProps.length() > 4 * 1024 * 1024) throw new IOException("Oversized state property table");
            }
            if (!isFinal && (!settings || isStatic)) continue;
            fields.append(isStatic ? "\tSTATIC " : isFinal ? "\tINSTANCE " : "\tMUTABLE ")
                    .append(symbol(field.fieldName().stringValue())).append(' ')
                    .append(symbol(field.fieldType().stringValue()));
            if (settings && !isStatic && isFinal && stringListSetting(field)) {
                fields.append("\tSTRING_LIST ").append(symbol(field.fieldName().stringValue())).append(' ')
                        .append(symbol(field.fieldType().stringValue()));
                stringLists = true;
            }
            if (fields.length() > 4 * 1024 * 1024) throw new IOException("Oversized registry field table");
        }
        emitGoal(fields);
        if (!mutableProps.isEmpty()) emitGoal(new StringBuilder(owner).append("\t<mutable-properties>\t-").append(mutableProps));
        if (settings) settingWrites(model, owner, false);
        boolean catnipSubclass = settings && model.superclass().map(parent ->
                parent.asInternalName().equals("net/createmod/catnip/config/ConfigBase")).orElse(false);
        for (var method : model.methods()) {
            String name = symbol(method.methodName().stringValue());
            String type = symbol(method.methodType().stringValue());
            if (name.equals("?") || type.equals("?")) continue;
            if (privateMembers && !name.startsWith("<") && method.code().isPresent()
                    && method.flags().has(java.lang.reflect.AccessFlag.PRIVATE)
                    && !method.flags().has(java.lang.reflect.AccessFlag.STATIC)
                    && !method.flags().has(java.lang.reflect.AccessFlag.BRIDGE))
                emitGoal(new StringBuilder(owner).append("\t<private>\t").append(name).append(type));
            boolean catnipMethod = catnipSubclass && (name.equals("i") || name.equals("b")
                    || (name.equals("getName") && type.equals("()Ljava/lang/String;")));
            if (settings && !name.equals("<init>") && !catnipMethod && !(method.flags().has(java.lang.reflect.AccessFlag.STATIC)
                    && (type.contains("$Builder;Ljava/lang/String;Ljava/lang/String;")
                    || (stringLists && type.equals("()Ljava/util/List;"))))) continue;
            tableMethod(owner, method, name, type, settings, intArrays, settings || typedTests);
        }
    }

    static void tableMethod(String owner, java.lang.classfile.MethodModel method, String name,
                            String type) throws IOException {
        tableMethod(owner, method, name, type, false);
    }

    static void tableMethod(String owner, java.lang.classfile.MethodModel method, String name,
                            String type, boolean settings) throws IOException {
        tableMethod(owner, method, name, type, settings, false, settings);
    }

    static void tableMethod(String owner, java.lang.classfile.MethodModel method, String name,
                            String type, boolean settings, boolean intArrays, boolean typedTests) throws IOException {
        var row = new StringBuilder(owner).append('\t').append(name).append('\t').append(type);
        boolean guardedEnum = name.equals("<enum-switch-init>");
        if (method.code().isEmpty() || (!guardedEnum && !method.code().get().exceptionHandlers().isEmpty())) {
            emitGoal(row.append("\t?"));
            return;
        }
        var code = method.code().get();
        var targets = new HashMap<Label, Integer>();
        int index = 0;
        for (var element : code) {
            if (element instanceof LabelTarget label) targets.put(label.label(), index);
            if (element instanceof Instruction) ++index;
        }
        if (guardedEnum) {
            var handlers = new StringBuilder(owner).append("\t<enum-switch-guards>\t()V");
            for (var h : code.exceptionHandlers()) {
                if (h.catchType().isEmpty() || !h.catchType().get().asInternalName().equals("java/lang/NoSuchFieldError")) {
                    emitGoal(row.append("\t?"));
                    return;
                }
                handlers.append("\tMISSING ").append(targets.getOrDefault(h.tryStart(), -1)).append(' ')
                        .append(targets.getOrDefault(h.tryEnd(), -1)).append(' ')
                        .append(targets.getOrDefault(h.handler(), -1));
            }
            emitGoal(handlers);
        }
        row.append(method.flags().has(java.lang.reflect.AccessFlag.STATIC) ? "\tSTATIC" : "\tINSTANCE");
        for (var element : code) {
            if (!(element instanceof Instruction op)) continue;
            if (op instanceof TableSwitchInstruction table) {
                emitSwitch(row, "TABLESWITCH", targets, table.defaultTarget(), table.cases());
            } else if (op instanceof LookupSwitchInstruction lookup) {
                emitSwitch(row, "LOOKUPSWITCH", targets, lookup.defaultTarget(), lookup.cases());
            } else row.append('\t').append(switch (op) {
                case BranchInstruction b -> op.opcode().name() + " " + targets.getOrDefault(b.target(), -1);
                case java.lang.classfile.instruction.LoadInstruction l -> "LOAD " + l.slot();
                case java.lang.classfile.instruction.StoreInstruction s -> "STORE " + s.slot();
                case java.lang.classfile.instruction.IncrementInstruction i -> "INC " + i.slot() + " " + i.constant();
                case java.lang.classfile.instruction.TypeCheckInstruction t when typedTests
                        && t.opcode() == java.lang.classfile.Opcode.INSTANCEOF ->
                        "INSTANCEOF " + symbol(t.type().asInternalName());
                case java.lang.classfile.instruction.NewPrimitiveArrayInstruction a
                        when intArrays && a.typeKind() == java.lang.classfile.TypeKind.INT -> "INT_ARRAY";
                case NewReferenceArrayInstruction a -> "ARRAY " + symbol(a.componentType().asInternalName());
                // Keep display-label concatenation distinct from a computed key or default.
                case InvokeDynamicInstruction d when settings
                        && d.bootstrapMethod().owner().descriptorString().equals("Ljava/lang/invoke/StringConcatFactory;")
                        && d.bootstrapMethod().methodName().equals("makeConcatWithConstants")
                        && d.type().equalsString("(Ljava/lang/String;)Ljava/lang/String;")
                        && d.bootstrapArgs().size() == 1 && d.bootstrapArgs().getFirst() instanceof String pattern
                        && pattern.length() <= 256 && pattern.indexOf(1) >= 0
                        && pattern.indexOf(1) == pattern.lastIndexOf(1) && pattern.indexOf(2) < 0 -> "LABEL_TEXT";
                case InvokeDynamicInstruction d -> tableLambda(d);
                case ConstantInstruction c when c.constantValue() instanceof Double d && Double.isFinite(d) -> "DOUBLE " + d;
                case ConstantInstruction c when typedTests && c.constantValue() instanceof Long l -> "LONG " + l;
                case ConstantInstruction c when typedTests && c.constantValue() instanceof ClassDesc literal ->
                    "CLASS " + symbol(literal.descriptorString());
                case ConstantInstruction c when settings && c.constantValue() instanceof String s ->
                        s.length() <= 256 && (s.matches("[a-zA-Z0-9_./-]+( [a-zA-Z0-9_./-]+)*")
                                || s.matches("#?[a-z0-9_.-]+:[a-z0-9_./-]+")) ? "STRING " + s : "TEXT";
                case ConstantInstruction c when c.constantValue() instanceof String s ->
                        s.length() > 256 ? "?" : s.matches("([a-zA-Z0-9_./-]|%s)+") ? "STRING " + s : "TEXT";
                default -> describe(op, true);
            });
            if (row.length() > 4 * 1024 * 1024) throw new IOException("Oversized table method");
        }
        emitGoal(row);
    }

    static String tableLambda(InvokeDynamicInstruction d) {
        var bootstrap = d.bootstrapMethod();
        if (bootstrap.owner().descriptorString().equals("Ljava/lang/invoke/StringConcatFactory;")
                && bootstrap.methodName().equals("makeConcatWithConstants")
                && d.type().equalsString("(Ljava/lang/String;)Ljava/lang/String;")
                && d.bootstrapArgs().size() == 1 && d.bootstrapArgs().getFirst() instanceof String pattern
                && pattern.length() <= 256 && pattern.matches("([a-z0-9_./-]|%s)*\\x01([a-z0-9_./-]|%s)*"))
            return "CONCAT " + pattern.replace((char) 1, '$');
        if (!bootstrap.owner().descriptorString().equals("Ljava/lang/invoke/LambdaMetafactory;")
                || !bootstrap.methodName().equals("metafactory") || d.bootstrapArgs().size() != 3
                || !(d.bootstrapArgs().get(1) instanceof DirectMethodHandleDesc handle)) return "?";
        var owner = handle.owner().descriptorString();
        return "LAMBDA " + symbol(d.name().stringValue()) + " " + symbol(d.type().stringValue())
                + " " + handle.kind().name() + " " + symbol(owner.substring(1, owner.length() - 1))
                + " " + symbol(handle.methodName()) + " " + symbol(handle.lookupDescriptor());
    }

    // Index exact dispatch candidates on a bounded set of allocation class
    // frames. An opaque declaration must shadow the same signature in a parent.
    static void receiverSites(java.lang.classfile.ClassModel model, String owner) throws IOException {
        emitGoal(new StringBuilder(owner).append("\t<receiver>\t-\tSUPER ")
                .append(model.superclass().map(t -> symbol(t.asInternalName())).orElse("?")));
        for (var method : model.methods()) {
            String name = symbol(method.methodName().stringValue());
            String desc = symbol(method.methodType().stringValue());
            if (name.equals("?") || desc.equals("?") || name.startsWith("<") || !desc.contains(")L")) continue;
            if (method.flags().has(java.lang.reflect.AccessFlag.PUBLIC)
                    && !method.flags().has(java.lang.reflect.AccessFlag.STATIC)) {
                tableMethod(owner, method, name, desc);
            } else {
                emitGoal(new StringBuilder(owner).append('\t').append(name).append('\t').append(desc).append("\t?"));
            }
        }
    }

    // Sparse auxiliary evidence for captured suppliers. Offsets count the same
    // instructions as --tables; other readers still see opaque computed names.
    static void variantSites(java.lang.classfile.ClassModel model, String owner) throws IOException {
        final String header = "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/invoke/MethodType;";
        final String result = ")Ljava/lang/invoke/CallSite;";
        final String concat = header + "Ljava/lang/String;[Ljava/lang/Object;" + result;
        final String lambda = header + "Ljava/lang/invoke/MethodType;Ljava/lang/invoke/MethodHandle;"
                + "Ljava/lang/invoke/MethodType;" + result;
        for (var method : model.methods()) {
            String name = symbol(method.methodName().stringValue());
            String type = symbol(method.methodType().stringValue());
            if (!method.flags().has(java.lang.reflect.AccessFlag.STATIC) || method.code().isEmpty()
                    || !method.code().get().exceptionHandlers().isEmpty() || name.equals("?") || type.equals("?")) continue;
            var row = new StringBuilder(owner).append('\t').append(name).append('\t').append(type);
            int pc = -1;
            for (var element : method.code().get()) {
                if (!(element instanceof Instruction)) continue;
                ++pc;
                if (!(element instanceof InvokeDynamicInstruction d)) continue;
                var bootstrap = d.bootstrapMethod();
                if (bootstrap.kind() != DirectMethodHandleDesc.Kind.STATIC) continue;
                if (bootstrap.owner().descriptorString().equals("Ljava/lang/invoke/StringConcatFactory;")
                        && bootstrap.methodName().equals("makeConcatWithConstants")
                        && bootstrap.lookupDescriptor().equals(concat)
                        && d.bootstrapArgs().size() == 1 && d.bootstrapArgs().getFirst() instanceof String pattern
                        && pattern.length() <= 256 && pattern.matches("[a-z0-9_./\\x01-]+") && pattern.indexOf(1) >= 0) {
                    row.append("\tJOIN ").append(pc).append(' ').append(symbol(d.type().stringValue()))
                            .append(' ').append(pattern.replace((char) 1, '$'));
                } else if (bootstrap.lookupDescriptor().equals(lambda) && tableLambda(d).startsWith("LAMBDA get ")
                        && d.bootstrapArgs().get(0) instanceof java.lang.constant.MethodTypeDesc erased
                        && erased.descriptorString().equals("()Ljava/lang/Object;")
                        && d.bootstrapArgs().get(2) instanceof java.lang.constant.MethodTypeDesc target) {
                    row.append("\tGET ").append(pc).append(' ').append(symbol(target.descriptorString()));
                } else continue;
                if (row.length() > 4 * 1024 * 1024) throw new IOException("Oversized variant sites");
            }
            if (row.indexOf("\tJOIN ") >= 0 || row.indexOf("\tGET ") >= 0) emitGoal(row);
        }
    }


    // Source-only signatures: existing service-site public rows do not prove
    // interface ownership, or distinguish abstract dispatch from static calls.
    static void settingsFacadeDeclarations(java.lang.classfile.ClassModel model, String owner) throws IOException {
        emitGoal(new StringBuilder(owner).append("\t<settings-facade>\t-"));
        if (!model.flags().has(java.lang.reflect.AccessFlag.INTERFACE)) return;
        for (var method : model.methods()) {
            var flags = method.flags();
            if (!flags.has(java.lang.reflect.AccessFlag.PUBLIC)
                    || !flags.has(java.lang.reflect.AccessFlag.ABSTRACT)
                    || flags.has(java.lang.reflect.AccessFlag.STATIC) || method.code().isPresent()) continue;
            String name = symbol(method.methodName().stringValue());
            String descriptor = symbol(method.methodType().stringValue());
            if (!name.equals("?") && !descriptor.equals("?"))
                emitGoal(new StringBuilder(owner).append('\t').append(name).append('\t').append(descriptor)
                        .append("\tINTERFACE_INSTANCE"));
        }
    }

    // Source-only witnesses for local ServiceLoader BlockEntityType suppliers.
    // Keep class literals and verified lambda shapes out of existing table formats.
    static void serviceFactorySites(java.lang.classfile.ClassModel model, String owner) throws IOException {
        final String bootstrapType = "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/invoke/MethodType;"
                + "Ljava/lang/invoke/MethodType;Ljava/lang/invoke/MethodHandle;Ljava/lang/invoke/MethodType;)"
                + "Ljava/lang/invoke/CallSite;";
        final String concatType = "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/invoke/MethodType;"
                + "Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/invoke/CallSite;";
        final String access = model.flags().has(java.lang.reflect.AccessFlag.INTERFACE) ? "INTERFACE"
                : model.flags().has(java.lang.reflect.AccessFlag.ABSTRACT) ? "ABSTRACT" : "CLASS";
        var marker = new StringBuilder(owner).append("\t<factory-service>\t-\t").append(access)
                .append(model.flags().has(java.lang.reflect.AccessFlag.PUBLIC) ? "\tPUBLIC" : "");
        for (var field : model.fields()) {
            if (field.flags().has(java.lang.reflect.AccessFlag.STATIC)
                    && !field.flags().has(java.lang.reflect.AccessFlag.FINAL)
                    && field.fieldType().equalsString("Lnet/minecraft/resources/ResourceKey;"))
                marker.append("\tMUTABLE_KEY ").append(symbol(field.fieldName().stringValue())).append(' ')
                        .append(field.fieldType().stringValue());
            if (marker.length() > 4 * 1024 * 1024) throw new IOException("Oversized service factory fields");
        }
        emitGoal(marker);
        for (var method : model.methods()) {
            String name = symbol(method.methodName().stringValue());
            String type = symbol(method.methodType().stringValue());
            if (name.equals("?") || type.equals("?")) continue;
            var row = new StringBuilder(owner).append('\t').append(name).append('\t').append(type);
            boolean isPublic = method.flags().has(java.lang.reflect.AccessFlag.PUBLIC);
            if (isPublic) row.append("\tPUBLIC");
            int start = row.length();
            if (method.code().isPresent() && method.code().get().exceptionHandlers().isEmpty()) {
                int pc = -1;
                for (var element : method.code().get()) {
                    if (!(element instanceof Instruction)) continue;
                    ++pc;
                    if (element instanceof ConstantInstruction c && c.constantValue() instanceof ClassDesc cls) {
                        row.append("\tLITERAL ").append(pc).append(' ').append(symbol(cls.descriptorString()));
                    } else if (element instanceof InvokeDynamicInstruction d) {
                        var bootstrap = d.bootstrapMethod();
                        if (bootstrap.kind() == DirectMethodHandleDesc.Kind.STATIC
                                && bootstrap.owner().descriptorString().equals("Ljava/lang/invoke/StringConcatFactory;")
                                && bootstrap.methodName().equals("makeConcatWithConstants")
                                && bootstrap.lookupDescriptor().equals(concatType)
                                && d.type().equalsString("(Ljava/lang/String;)Ljava/lang/String;")
                                && d.bootstrapArgs().size() == 1 && d.bootstrapArgs().getFirst() instanceof String pattern
                                && pattern.length() <= 256 && pattern.indexOf(1) >= 0
                                && pattern.indexOf(1) == pattern.lastIndexOf(1) && pattern.indexOf(2) < 0) {
                            row.append("\tTEXT_CONCAT ").append(pc);
                        } else if (bootstrap.kind() == DirectMethodHandleDesc.Kind.STATIC
                                && bootstrap.owner().descriptorString().equals("Ljava/lang/invoke/LambdaMetafactory;")
                                && bootstrap.methodName().equals("metafactory") && bootstrap.lookupDescriptor().equals(bootstrapType)
                                && d.bootstrapArgs().size() == 3
                                && d.bootstrapArgs().getFirst() instanceof java.lang.constant.MethodTypeDesc erased
                                && d.bootstrapArgs().get(1) instanceof DirectMethodHandleDesc
                                && d.bootstrapArgs().get(2) instanceof java.lang.constant.MethodTypeDesc target) {
                            row.append("\tSAM ").append(pc).append(' ').append(symbol(erased.descriptorString()))
                                    .append(' ').append(symbol(target.descriptorString()));
                        }
                    }
                    if (row.length() > 4 * 1024 * 1024) throw new IOException("Oversized service factory sites");
                }
            }
            if (isPublic || row.length() > start) emitGoal(row);
        }
    }

    public static void main(String[] args) throws IOException {
        var input = new DataInputStream(System.in);
        if (args.length == 1 && args[0].equals("--request-stream")) {
            serve(input);
        } else {
            readRequest(input, args);
        }
    }

    // One trusted local parser process, not a class loader or a network service.
    // Each request still has the old options, exact class frames, separate
    // emission budget, source digests and complete response/error boundary.
    static void serve(DataInputStream input) throws IOException {
        PrintStream original = System.out;
        var wire = new DataOutputStream(original);
        while (true) {
            int count;
            try {
                count = input.readInt();
            } catch (EOFException end) {
                return;
            }
            if (count < 0 || count > 8) throw new IOException("Invalid reader options");
            String[] options = new String[count];
            for (int i = 0; i < count; i++) {
                options[i] = input.readUTF();
                if (options[i].length() > 128) throw new IOException("Invalid reader option length");
            }
            var output = new FramedOutput(wire);
            // Retain the standalone reader's actual encoding and line endings.
            // The fixed-size frame buffer avoids a second full Java output copy.
            var response = new PrintStream(output, false, original.charset());
            System.setOut(response);
            try {
                readRequest(input, options);
                if (response.checkError()) throw new IOException("Registration response failed");
                output.finish();
            } finally {
                System.setOut(original);
            }
        }
    }

    static final class FramedOutput extends OutputStream {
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

    static void readRequest(DataInputStream input, String[] args) throws IOException {
        emitted = 0;
        boolean multipleViews = args.length > 0 && args[0].equals("--index-views");
        List<String> views = multipleViews ? List.of(args).subList(1, args.length) : List.of();
        if (multipleViews && (views.size() < 2 || views.size() > INDEX_VIEWS.size()
                || !INDEX_VIEWS.containsAll(views) || new HashSet<>(views).size() != views.size()))
            throw new IOException("Invalid registration index views");
        boolean privateMembers = args.length == 2 && Set.of("--tables", "--typed-tables").contains(args[0])
                && args[1].equals("--private-members");
        boolean pinnedSources = args.length == 2 && args[1].equals("--source-digest")
                && Set.of("--tables", "--entities", "--guarded-item-use").contains(args[0]);
        MessageDigest sourceDigests = null;
        if (pinnedSources) {
            try {
                sourceDigests = MessageDigest.getInstance("SHA-256");
            } catch (NoSuchAlgorithmException error) {
                throw new IOException("Missing class-frame SHA-256", error);
            }
        }
        for (int size; (size = input.readInt()) != 0; ) {
            // A frame boundary separates releases, including ones with no methods.
            if (size == -1) {
                System.out.println("=");
                continue;
            }
            if (size < 0 || size > 32 * 1024 * 1024) throw new IOException("Invalid class length");
            var bytes = new byte[size];
            input.readFully(bytes);
            if (multipleViews) {
                var model = ClassFile.of().parse(bytes);
                for (int view = 0; view < views.size(); ++view) {
                    System.out.println("@view:" + view);
                    readModel(model, bytes, views.get(view), false, null);
                }
            } else {
                read(bytes, args.length == 1 || privateMembers || pinnedSources ? args[0] : "", privateMembers, sourceDigests);
            }
        }
    }
}
