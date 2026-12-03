import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.security.ProtectionDomain;
import org.objectweb.asm.*;

public class DecorationTrace {
    public static void premain(String args, Instrumentation inst) {
        inst.addTransformer(new ClassFileTransformer() {
            @Override
            public byte[] transform(ClassLoader loader, String name, Class<?> type,
                    ProtectionDomain domain, byte[] bytes) {
                if (!"net/minecraft/world/level/chunk/ChunkGenerator".equals(name)) return null;
                ClassReader reader = new ClassReader(bytes);
                ClassWriter writer = new ClassWriter(reader, ClassWriter.COMPUTE_MAXS);
                reader.accept(new ClassVisitor(Opcodes.ASM9, writer) {
                    @Override
                    public MethodVisitor visitMethod(int access, String method, String desc,
                            String signature, String[] exceptions) {
                        MethodVisitor base = super.visitMethod(access, method, desc, signature, exceptions);
                        if (!method.equals("applyBiomeDecoration")) return base;
                        return new MethodVisitor(Opcodes.ASM9, base) {
                            private void emit(String label) {
                                mv.visitFieldInsn(Opcodes.GETSTATIC, "java/lang/System", "out", "Ljava/io/PrintStream;");
                                mv.visitLdcInsn(label);
                                mv.visitVarInsn(Opcodes.ALOAD, 2);
                                mv.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "net/minecraft/world/level/chunk/ChunkAccess",
                                        "getPos", "()Lnet/minecraft/world/level/ChunkPos;", false);
                                mv.visitMethodInsn(Opcodes.INVOKESTATIC, "java/lang/String", "valueOf",
                                        "(Ljava/lang/Object;)Ljava/lang/String;", false);
                                mv.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "java/lang/String", "concat",
                                        "(Ljava/lang/String;)Ljava/lang/String;", false);
                                mv.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "java/io/PrintStream", "println",
                                        "(Ljava/lang/String;)V", false);
                            }
                            @Override public void visitCode() {
                                super.visitCode();
                                emit("MMCREPLAY_BEGIN ");
                            }
                            @Override public void visitInsn(int opcode) {
                                if (opcode == Opcodes.RETURN) emit("MMCREPLAY_END ");
                                super.visitInsn(opcode);
                            }
                        };
                    }
                }, 0);
                return writer.toByteArray();
            }
        });
    }
}
