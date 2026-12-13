package dev.moddedmc.companion;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.mixin.ItemRenderStateAccessor;
import java.util.function.Consumer;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.state.VillagerRenderState;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.special.SpecialModelRenderer;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.entity.EntityTypes;
import net.minecraft.world.entity.npc.villager.Villager;
import net.minecraft.world.entity.npc.villager.VillagerData;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomModelData;
import net.minecraft.world.level.Level;
import org.joml.Vector3f;
import org.joml.Vector3fc;

public final class VillagerCapsuleRenderer implements SpecialModelRenderer<VillagerRenderState> {
    private static final Identifier MODEL = Identifier.fromNamespaceAndPath("easy_villagers", "villager");
    private static final VillagerCapsuleRenderer INSTANCE = new VillagerCapsuleRenderer();
    private static final Vector3fc[] BOUNDS = {
        new Vector3f(-0.25f, -0.5f, -0.25f), new Vector3f(0.25f, 0.5f, 0.25f),
    };

    public static void decorate(ItemStackRenderState state, ItemStack stack, Level level) {
        if (!Companion.negotiated() || !(level instanceof ClientLevel clientLevel)
                || !MODEL.equals(stack.get(DataComponents.ITEM_MODEL))) return;
        // Keep the baked display transform for the current hand, GUI or ground context.
        var layers = (ItemRenderStateAccessor) state;
        if (layers.moddedmc$layerCount() != 1) return;
        VillagerRenderState villager = INSTANCE.project(stack, clientLevel);
        state.appendModelIdentityElement(MODEL);
        state.appendModelIdentityElement(villager.villagerData);
        state.appendModelIdentityElement(villager.isBaby);
        var layer = layers.moddedmc$layers()[0];
        layer.setUsesBlockLight(true);
        layer.setExtents(() -> BOUNDS);
        layer.setupSpecialModel(INSTANCE, villager);
    }

    private VillagerRenderState project(ItemStack stack, ClientLevel level) {
        var visual = stack.getOrDefault(DataComponents.CUSTOM_MODEL_DATA, CustomModelData.EMPTY);
        var fallback = Villager.createDefaultVillagerData();
        var registries = level.registryAccess();
        var typeId = readId(visual.getString(0));
        var jobId = readId(visual.getString(1));
        var types = registries.lookupOrThrow(Registries.VILLAGER_TYPE);
        var jobs = registries.lookupOrThrow(Registries.VILLAGER_PROFESSION);
        var type = typeId == null ? null : types.get(typeId).orElse(null);
        var job = jobId == null ? null : jobs.get(jobId).orElse(null);
        Float rawLevel = visual.getFloat(0);
        int professionLevel = rawLevel == null ? 1 : Math.clamp(rawLevel.intValue(), 1, 5);
        var villager = new VillagerRenderState();
        villager.entityType = EntityTypes.VILLAGER;
        villager.villagerData = new VillagerData(type == null ? fallback.type() : type,
                job == null ? fallback.profession() : job, professionLevel);
        villager.isBaby = Boolean.TRUE.equals(visual.getBoolean(0));
        return villager;
    }

    private static Identifier readId(String raw) {
        return raw == null || raw.length() > 128 ? null : Identifier.tryParse(raw);
    }

    @Override
    public VillagerRenderState extractArgument(ItemStack stack) {
        var level = Minecraft.getInstance().level;
        return level == null ? null : project(stack, level);
    }

    @Override
    public void submit(VillagerRenderState state, PoseStack poses, SubmitNodeCollector collector,
            int light, int overlay, boolean foil, int outline) {
        if (state == null) return;
        var dispatcher = Minecraft.getInstance().getEntityRenderDispatcher();
        var renderer = dispatcher.getRenderer(state);
        state.lightCoords = LightCoordsUtil.FULL_BRIGHT;
        state.outlineColor = outline;
        renderer.submit(state, poses, collector, new CameraRenderState());
    }

    @Override
    public void getExtents(Consumer<Vector3fc> points) {
        for (var point : BOUNDS) points.accept(point);
    }
}
