package dev.moddedmc.companion;

import com.mojang.blaze3d.vertex.PoseStack;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.WeakHashMap;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.MapRenderState;
import net.minecraft.client.renderer.texture.TextureAtlas;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;

/** Render namespaced native waypoints without changing the stock map raster or ordinary markers. */
public final class MapWaypoints {
    private static final String PREFIX = "moddedmc:map_overlay/";
    private static final Identifier STOCK_WAYPOINT = Identifier.withDefaultNamespace("red_x");
    private static final Map<MapRenderState, Snapshot> EXTRACTED =
            Collections.synchronizedMap(new WeakHashMap<>());

    private record Waypoint(byte x, byte z, Component caption, TextureAtlasSprite sprite) {}
    private record Snapshot(Identifier texture, List<Waypoint> waypoints) {}

    private MapWaypoints() {}

    public static void extract(MapRenderState state, TextureAtlas atlas) {
        EXTRACTED.remove(state);
        List<Waypoint> overlays = null;
        var decorations = state.decorations.iterator();
        while (decorations.hasNext()) {
            var decoration = decorations.next();
            if (decoration.name == null || !decoration.atlasSprite.contents().name().equals(STOCK_WAYPOINT)) continue;
            String tag = decoration.name.getStyle().getInsertion();
            if (tag == null || tag.length() > PREFIX.length() + 128 || !tag.startsWith(PREFIX)) continue;
            Identifier key = Identifier.tryParse(tag.substring(PREFIX.length()));
            if (key == null) continue;
            var sprite = atlas.getSprite(key);
            if (!sprite.contents().name().equals(key)) continue;

            if (overlays == null) overlays = new ArrayList<>();
            overlays.add(new Waypoint(decoration.x, decoration.y, decoration.name, sprite));
            decorations.remove();
        }
        if (overlays != null) EXTRACTED.put(state, new Snapshot(state.texture, List.copyOf(overlays)));
    }

    public static void submit(MapRenderState state, PoseStack pose, SubmitNodeCollector collector, int light) {
        var snapshot = EXTRACTED.get(state);
        // Cartography and custom map canvases can reuse this state with a different texture.
        if (snapshot == null || !Objects.equals(snapshot.texture(), state.texture)) return;
        var overlays = snapshot.waypoints();
        Font font = Minecraft.getInstance().font;
        for (int i = 0; i < overlays.size(); i++) {
            var marker = overlays.get(i);
            var sprite = marker.sprite();
            float layer = -0.001f * i;
            pose.pushPose();
            pose.translate(64 + marker.x() / 2.0, 64 + marker.z() / 2.0, -0.02);
            pose.pushPose();
            pose.translate(0.5, 0, 0);
            pose.scale(4.5f, 4.5f, 3);
            collector.submitCustomGeometry(pose, RenderTypes.text(sprite.atlasLocation()), (position, output) -> {
                var matrix = position.pose();
                output.addVertex(matrix, -1, 1, layer).setColor(-1).setUv(sprite.getU0(), sprite.getV0()).setLight(light);
                output.addVertex(matrix, 1, 1, layer).setColor(-1).setUv(sprite.getU1(), sprite.getV0()).setLight(light);
                output.addVertex(matrix, 1, -1, layer).setColor(-1).setUv(sprite.getU1(), sprite.getV1()).setLight(light);
                output.addVertex(matrix, -1, -1, layer).setColor(-1).setUv(sprite.getU0(), sprite.getV1()).setLight(light);
            });
            pose.popPose();
            // Text is submitted in its own ordered pass. Mirror the native map
            // renderer's depth transform so the caption sits above its backdrop.
            pose.translate(0, 6, -0.005);
            pose.scale(0.8f, 0.8f, -1);
            pose.translate(0, 0, 0.1);
            collector.order(1).submitText(pose, 0.5f - font.width(marker.caption()) / 2.0f, 0,
                    marker.caption().getVisualOrderText(), false, Font.DisplayMode.NORMAL, light,
                    -1, Integer.MIN_VALUE, 0);
            pose.popPose();
        }
    }
}
