package dev.moddedmc.companion;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.WeakHashMap;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.block.dispatch.BlockStateModelPart;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.client.resources.model.geometry.ItemQuads;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.util.RandomSource;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomData;

/** Retile bounded parts of an authored item model using already baked block materials. */
public final class ItemSpriteSubstitution {
    private static final String KEY = "moddedmc:item_sprite_substitutions";
    private static final CompoundTag REQUEST_MARKER = requestMarker();
    private static final int MAX_PARTS = 8;
    private static final int MAX_MODELS = 256;
    private static final Map<CustomData, Map<Identifier, Identifier>> REQUESTS = new WeakHashMap<>();
    private static final Map<ModelKey, ItemQuads> MODELS = new LinkedHashMap<>(16, 0.75f, true);
    private static ResourceManager resources;

    private record ModelKey(ItemQuads geometry, Map<Identifier, Identifier> materials) {}
    private record SampleKey(Identifier block, Direction direction) {}
    private record Sample(TextureAtlasSprite sprite, BakedQuad.MaterialInfo donor) {}

    private ItemSpriteSubstitution() {}

    private static CompoundTag requestMarker() {
        var tag = new CompoundTag();
        tag.put(KEY, new CompoundTag());
        return tag;
    }

    public static ItemQuads quads(ItemStack stack, ItemQuads original) {
        var custom = stack.get(DataComponents.CUSTOM_DATA);
        if (custom == null || original.isEmpty() || !custom.matchedBy(REQUEST_MARKER)) return original;
        synchronized (MODELS) {
            var substitutions = REQUESTS.computeIfAbsent(custom, ItemSpriteSubstitution::read);
            if (substitutions.isEmpty()) return original;
            var client = Minecraft.getInstance();
            if (resources != client.getResourceManager()) {
                resources = client.getResourceManager();
                MODELS.clear();
            }
            var key = new ModelKey(original, substitutions);
            var cached = MODELS.get(key);
            if (cached != null) return cached;
            var quads = compose(client, original, substitutions);
            if (MODELS.size() >= MAX_MODELS) MODELS.remove(MODELS.keySet().iterator().next());
            MODELS.put(key, quads);
            return quads;
        }
    }

    private static Map<Identifier, Identifier> read(CustomData custom) {
        var tag = custom.copyTag().getCompoundOrEmpty(KEY);
        if (tag.isEmpty() || tag.size() > MAX_PARTS) return Map.of();
        var wanted = new HashMap<Identifier, Identifier>();
        for (var name : tag.keySet()) {
            var target = tag.getStringOr(name, "");
            if (name.length() > 128 || target.length() > 128) return Map.of();
            var source = Identifier.tryParse(name);
            var block = Identifier.tryParse(target);
            if (source == null || block == null || target.isEmpty()
                    || BuiltInRegistries.BLOCK.getOptional(block).isEmpty()) return Map.of();
            wanted.put(source, block);
        }
        return Map.copyOf(wanted);
    }

    private static ItemQuads compose(Minecraft client, ItemQuads original,
            Map<Identifier, Identifier> targets) {
        var samples = new HashMap<SampleKey, Sample>();
        var result = new ArrayList<BakedQuad>(original.all().size());
        boolean changed = false;
        for (var quad : original.all()) {
            var src = quad.materialInfo().sprite();
            var block = targets.get(src.contents().name());
            if (block == null) {
                result.add(quad);
                continue;
            }
            var sample = samples.computeIfAbsent(new SampleKey(block, quad.direction()),
                    key -> sample(client, key));
            if (sample == null || !src.atlasLocation().equals(sample.sprite().atlasLocation())) {
                result.add(quad);
                continue;
            }
            var tiled = ConnectedTextures.retile(quad, sample.sprite(), 0, 1);
            result.add(withLayer(tiled, sample.donor()));
            changed = true;
        }
        return changed ? ItemQuads.split(result) : original;
    }

    private static Sample sample(Minecraft client, SampleKey key) {
        var block = BuiltInRegistries.BLOCK.getOptional(key.block()).orElse(null);
        if (block == null) return null;
        var model = client.getModelManager().getBlockStateModelSet().get(block.defaultBlockState());
        var parts = new ArrayList<BlockStateModelPart>();
        model.collectParts(RandomSource.create(0), parts);
        for (var part : parts) {
            var face = first(part.getQuads(key.direction()), key.direction());
            if (face == null) face = first(part.getQuads(null), key.direction());
            if (face != null) return new Sample(face.sprite(), face);
        }
        return new Sample(model.particleMaterial().sprite(), null);
    }

    private static BakedQuad.MaterialInfo first(List<BakedQuad> quads, Direction direction) {
        for (var q : quads) {
            if (q.direction() == direction) return q.materialInfo();
        }
        return null;
    }

    private static BakedQuad withLayer(BakedQuad quad, BakedQuad.MaterialInfo donor) {
        if (donor == null || donor.itemRenderType() == null) return quad;
        var template = quad.materialInfo();
        var material = new BakedQuad.MaterialInfo(template.sprite(), donor.layer(), donor.itemRenderType(),
                donor.itemGlintRenderType(), donor.itemGlintSpecialRenderType(), template.tintIndex(),
                template.shadeDirectionOverride(), template.lightEmission());
        return new BakedQuad(quad.position0(), quad.position1(), quad.position2(), quad.position3(),
                quad.packedUV0(), quad.packedUV1(), quad.packedUV2(), quad.packedUV3(), quad.direction(), material);
    }
}
