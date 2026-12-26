package dev.moddedmc.companion.ponder;

import com.mojang.blaze3d.platform.InputConstants;
import dev.moddedmc.companion.mixin.GuiGraphicsExtractorAccessor;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.util.FormattedCharSequence;
import net.minecraft.util.Mth;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.phys.AABB;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.jspecify.annotations.Nullable;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/** Plays an item's Ponder scenes: drag to turn, space to pause, R to replay, arrows to switch scenes. */
final class PonderScreen extends Screen {
    private static final int TEXT_WIDTH = 150;
    private static final int FADE_TICKS = 5;
    private static final float DEFAULT_PITCH = 30;
    private static final float DEFAULT_YAW = -135;
    private static int animationTicks;

    private final @Nullable Screen parent;
    private final ItemStack item;
    private final List<PonderScene> scenes;
    private int index;
    private PonderPlayback playback;
    private boolean paused;
    private float dragYaw, dragPitch;

    PonderScreen(@Nullable Screen parent, ItemStack item, List<PonderScene> scenes) {
        super(Component.literal("Ponder"));
        this.parent = parent;
        this.item = item;
        this.scenes = scenes;
        this.playback = new PonderPlayback(scenes.getFirst());
    }

    private PonderScene scene() {
        return scenes.get(index);
    }

    private void open(int scene) {
        index = Math.floorMod(scene, scenes.size());
        playback = new PonderPlayback(scene());
        paused = false;
    }

    private void seek(int tick) {
        playback = new PonderPlayback(scene());
        playback.advanceTo(Math.max(0, tick));
    }

    @Override
    public void tick() {
        if (!paused) {
            animationTicks++;
            if (!playback.finished()) playback.advanceTo(playback.tick + 1);
        }
    }

    // ---- layout ----

    private int viewTop() { return 34; }
    private int viewBottom() { return height - 30; }

    private float blockScale() {
        int[] size = scene().size;
        float edge = Math.max(Math.max(size[0], size[2]), size[1]);
        float fit = Math.min(width, viewBottom() - viewTop()) / (edge * 1.7f);
        return fit * scene().scale;
    }

    private PonderRenderer.Frame frame(float partial) {
        float time = playback.tick - 1 + partial;
        float animationTime = animationTicks + partial;
        List<PonderRenderer.Part> parts = new ArrayList<>();
        List<PonderRenderer.Animated> animated = new ArrayList<>();
        List<PonderRenderer.Cuboid> cuboids = new ArrayList<>();
        Map<Long, PonderWire.Placement> visible = new HashMap<>();
        Map<Long, PonderRenderer.Part> actorBases = new HashMap<>();
        for (var entry : playback.blocks.entrySet()) {
            PonderPlayback.Live live = entry.getValue();
            if (!live.visible) continue;
            Vector3f position = new Vector3f(live.x, live.y, live.z);
            float shown = live.showTicks == 0 ? 1 : PonderPlayback.ease((time - live.shownAt) / live.showTicks);
            var normal = live.direction.getUnitVec3f();
            position.sub(new Vector3f(normal).mul(1 - shown));
            if (live.hiddenAt != Integer.MIN_VALUE) {
                float hidden = live.hideTicks == 0 ? 1 : (time - live.hiddenAt) / live.hideTicks;
                if (hidden >= 1) continue;
                position.add(new Vector3f(normal).mul(PonderPlayback.ease(hidden)));
            }
            var placement = PonderPlayback.sectionPlacement(new Vector3f(live.x, live.y, live.z),
                    position, live.transforms, time);
            position = placement.position();
            var rotation = placement.rotation();
            var pivot = placement.pivot();
            float angle = live.previousAngle + (live.angle - live.previousAngle) * partial;
            if (Math.abs(live.angle - live.previousAngle) > Mth.PI) angle = live.angle;
            float bearingAngle = 0;
            for (var turn : live.turns) {
                if (time >= turn.start()) {
                    bearingAngle += turn.progress(time) * turn.degrees().x * Mth.DEG_TO_RAD;
                }
            }
            float overlayAngle = live.animation != null && live.animation.staticOverlay() ? 0 : angle + bearingAngle;
            var base = new PonderRenderer.Part(List.of(live.x, live.y, live.z),
                    scene().palette.get(live.palette), position, overlayAngle, rotation, pivot);
            parts.add(base);
            visible.put(entry.getKey(), placement);
            actorBases.put(entry.getKey(), base);
            if (live.cuboid != null && live.cuboid.isVisible()) {
                cuboids.add(live.cuboid.draw(base.block(), placement));
            }
            if (!playback.wires.isEmpty() || live.animation != null) {
                if (live.animation != null) {
                    for (var part : live.animation.poses(animationTime, partial, bearingAngle, angle)) {
                        var center = placement.tip(new Vector3f(live.x + .5f, live.y + .5f, live.z + .5f).add(part.offset()));
                        var orientation = rotation == null ? part.rotation() : new Quaternionf(rotation).mul(part.rotation());
                        animated.add(new PonderRenderer.Animated(base.block(), part, center, orientation, base));
                    }
                }
            }
        }
        for (var draw : playback.actors.draws(time, partial)) {
            var cell = draw.anchor();
            var placement = cell == null ? null : visible.get(cell.key());
            if (cell != null && placement == null) continue;
            var base = cell == null ? null : actorBases.get(cell.key());
            var position = placement == null ? draw.position() : placement.tip(draw.position());
            var rotation = placement == null || placement.rotation() == null ? draw.rotation()
                    : new Quaternionf(placement.rotation()).mul(draw.rotation());
            var offset = cell == null ? draw.position() : new Vector3f(draw.position()).sub(cell.center());
            var part = new PonderPartAnimation.Pose(draw.name(), net.minecraft.resources.Identifier.parse(draw.model()),
                    offset, draw.rotation(), draw.scale(), draw.tint(), draw.progress(), draw.extension(), draw.active());
            animated.add(new PonderRenderer.Animated(base == null ? List.of() : base.block(), part,
                    position, rotation, base, draw.context(), draw.halfTurn()));
        }
        List<PonderRenderer.Box> outlines = new ArrayList<>();
        for (var outline : playback.outlines.values()) {
            if (time >= outline.start() && time < outline.start() + outline.ticks()) {
                float chase = PonderPlayback.ease((time - outline.start()) / PonderPlayback.CHASE_TICKS);
                AABB from = outline.from(), to = outline.box();
                AABB box = new AABB(Mth.lerp(chase, from.minX, to.minX), Mth.lerp(chase, from.minY, to.minY),
                        Mth.lerp(chase, from.minZ, to.minZ), Mth.lerp(chase, from.maxX, to.maxX),
                        Mth.lerp(chase, from.maxY, to.maxY), Mth.lerp(chase, from.maxZ, to.maxZ));
                outlines.add(new PonderRenderer.Box(box, outline.color()));
            }
        }
        List<PonderRenderer.Held> items = new ArrayList<>();
        for (var shown : playback.items) {
            if (time < shown.start() || time >= shown.start() + shown.ticks()) continue;
            float drop = 1 - PonderPlayback.ease((time - shown.start()) / PonderPlayback.SECTION_TICKS);
            Vector3f position = new Vector3f(shown.position())
                    .add(new Vector3f(shown.direction().getUnitVec3f()).mul(-drop));
            items.add(new PonderRenderer.Held(position, shown.item()));
        }
        // Indicator particles orbit at a quarter turn per second in the block's direction.
        for (var indicator : playback.indicators) {
            float age = time - indicator.start();
            if (age < 0 || age >= PonderPlayback.INDICATOR_TICKS) continue;
            float fade = 1 - age / PonderPlayback.INDICATOR_TICKS;
            float turn = Math.signum(indicator.speed()) * age * Mth.HALF_PI / 20;
            for (int i = 0; i < 8; i++) {
                float a = turn + i * Mth.TWO_PI / 8, r = 0.7f;
                float u = Mth.cos(a) * r, v = Mth.sin(a) * r;
                Vector3f p = switch (indicator.axis()) {
                    case 'x' -> new Vector3f(0, u, v);
                    case 'z' -> new Vector3f(u, v, 0);
                    default -> new Vector3f(u, 0, v);
                };
                p.add(indicator.center());
                float h = 0.04f * fade + 0.01f;
                outlines.add(new PonderRenderer.Box(new AABB(p.x - h, p.y - h, p.z - h, p.x + h, p.y + h, p.z + h),
                        PonderPlayback.speedColor(indicator.speed())));
            }
        }
        List<PonderWire.Draw> wires = new ArrayList<>();
        for (var wire : playback.wires.values()) {
            if (time < wire.start()) continue;
            var mesh = wire.link().resolve(visible);
            if (mesh != null) {
                var quads = mesh.quads();
                if (!quads.isEmpty()) wires.add(new PonderWire.Draw(mesh, quads));
            }
        }
        int[] size = scene().size;
        Vector3f center = new Vector3f(size[0] / 2f, size[1] / 3f - scene().offsetY, size[2] / 2f);
        List<PonderRenderer.LinkVisual> links = new ArrayList<>();
        for (var link : playback.actors.linkPulses(time)) {
            var placement = visible.get(link.cell().key());
            if (placement == null) continue;
            var rotation = link.bulbRotation();
            var bulb = link.cell().center().add(new Vector3f(link.bulbOffset()).sub(.5f,.5f,.5f).rotate(rotation));
            var sprite = link.cell().center().add(0,1,0);
            if (placement.rotation() != null) rotation = new Quaternionf(placement.rotation()).mul(rotation);
            links.add(new PonderRenderer.LinkVisual(link.cell(), placement.tip(bulb), rotation,
                    placement.tip(sprite), link.sprite(time), PonderActors.LinkPulse.glow(link.age(time))));
        }
        List<PonderFilterSlot.Highlight> filterHighlights = new ArrayList<>();
        for (var slot : playback.filterSlots) {
            var highlight = slot.sample(time);
            if (highlight != null) filterHighlights.add(highlight);
        }
        float pitch = DEFAULT_PITCH + dragPitch;
        float yaw = DEFAULT_YAW + playback.cameraYaw + dragYaw;
        var effects = playback.effects.frame(playback.tick - 1, partial, pitch, yaw);
        return new PonderRenderer.Frame(scene().id.toString(), time, animationTime, parts, animated, outlines,
                items, wires, links, cuboids, filterHighlights, effects, pitch, yaw, center);
    }

    /** GUI position of a scene point, matching {@link PonderRenderer#transform}. */
    private float[] project(PonderRenderer.Frame frame, Vector3f point) {
        Matrix4f matrix = new Matrix4f()
                .rotateZ(Mth.PI)
                .rotateX(-frame.pitch() * Mth.DEG_TO_RAD)
                .rotateY(frame.yaw() * Mth.DEG_TO_RAD)
                .translate(-frame.center().x, -frame.center().y, -frame.center().z);
        Vector3f v = matrix.transformPosition(new Vector3f(point));
        float scale = blockScale();
        float cx = width / 2f;
        float cy = (viewTop() + viewBottom()) / 2f;
        return new float[]{cx + v.x * scale, cy + v.y * scale};
    }

    // ---- drawing ----

    @Override
    public void extractBackground(GuiGraphicsExtractor graphics) {
        graphics.fillGradient(0, 0, width, height, 0xF0101014, 0xF01C1C24);
    }

    @Override
    public void extractRenderState(GuiGraphicsExtractor graphics) {
        int mouseX = graphics.mouseX(), mouseY = graphics.mouseY();
        float partial = graphics.partialTicks();
        super.extractRenderState(graphics);
        float time = playback.tick - 1 + (paused ? 1 : partial);
        PonderRenderer.Frame frame = frame(paused ? 1 : partial);
        ((GuiGraphicsExtractorAccessor) graphics).moddedmc$guiRenderState().addPicturesInPictureState(
                new PonderRenderer.State(frame, 0, viewTop(), width, viewBottom(), blockScale(), null));
        graphics.nextStratum();

        graphics.item(item, 8, 8);
        graphics.text(font, Component.literal("Pondering about..."), 30, 6, 0xFF9A9AA6, false);
        graphics.text(font, Component.translatable(scene().title), 30, 17, 0xFFF2F2F2, false);
        if (scenes.size() > 1) {
            String counter = (index + 1) + "/" + scenes.size();
            graphics.text(font, counter, width - 8 - font.width(counter), 8, 0xFF9A9AA6, false);
        }
        if (!PonderIndex.tags(scene().id).isEmpty())
            graphics.text(font, "Tags [T]", width - 8 - font.width("Tags [T]"), 18, 0xFFDDC166, false);

        for (var text : playback.texts) {
            if (time < text.start() || time >= text.start() + text.ticks()) continue;
            float fade = Math.min(1, Math.min(time - text.start(), text.start() + text.ticks() - time) / FADE_TICKS);
            drawText(graphics, frame, text, fade);
        }
        for (var controls : playback.controls) {
            if (time < controls.start() || time >= controls.start() + controls.ticks()) continue;
            drawControls(graphics, frame, controls);
        }
        drawTimeline(graphics, mouseX, mouseY);
    }

    private void drawText(GuiGraphicsExtractor graphics, PonderRenderer.Frame frame, PonderPlayback.Text text, float fade) {
        int alpha = Math.max(8, (int) (fade * 255)) << 24;
        List<FormattedCharSequence> lines = font.split(text.text(), TEXT_WIDTH);
        int boxWidth = 0;
        for (var line : lines) boxWidth = Math.max(boxWidth, font.width(line));
        int boxHeight = lines.size() * 10;
        int x, y;
        if (text.point() != null) {
            float[] at = project(frame, text.point());
            x = (int) at[0] + (text.near() ? 24 : 40);
            y = (int) at[1] - (text.near() ? 28 : 40);
            x = Math.max(6, Math.min(x, width - boxWidth - 10));
            y = Math.max(viewTop() + 4, Math.min(y, viewBottom() - boxHeight - 8));
            int color = alpha | text.color();
            graphics.fill((int) at[0] - 1, (int) at[1] - 1, (int) at[0] + 2, (int) at[1] + 2, color);
            line(graphics, at[0], at[1], x - 4, y + boxHeight / 2f, color);
        } else {
            x = (width - boxWidth) / 2;
            y = viewTop() + 6;
        }
        graphics.fill(x - 4, y - 4, x + boxWidth + 4, y + boxHeight + 3, (alpha & 0xE0000000) | 0x14141A);
        graphics.outline(x - 5, y - 5, boxWidth + 10, boxHeight + 9, alpha | text.color());
        for (int i = 0; i < lines.size(); i++) {
            graphics.text(font, lines.get(i), x, y + i * 10, alpha | 0xF2F2F2, false);
        }
    }

    private void drawControls(GuiGraphicsExtractor graphics, PonderRenderer.Frame frame, PonderPlayback.Controls controls) {
        float[] at = project(frame, controls.point());
        var normal = controls.pointing().getUnitVec3f();
        // The prompt sits away from where its arrow points, like Ponder's input overlay.
        int x = (int) (at[0] - normal.x() * 28);
        int y = (int) (at[1] + normal.y() * 28 - normal.z() * 14);
        String label = switch (controls.action()) {
            case "left" -> "Left Click";
            case "right" -> "Right Click";
            case "scroll" -> "Scroll";
            default -> "";
        };
        if (controls.sneak()) label = label.isEmpty() ? "Sneak" : "Sneak + " + label;
        if (controls.control()) label = label.isEmpty() ? "Ctrl" : "Ctrl + " + label;
        int itemWidth = controls.item().isEmpty() ? 0 : 18;
        int boxWidth = font.width(label) + itemWidth + 8;
        graphics.fill(x - boxWidth / 2, y - 11, x + boxWidth / 2, y + 11, 0xE014141A);
        graphics.outline(x - boxWidth / 2 - 1, y - 12, boxWidth + 2, 24, 0xFF7FCDE0);
        if (itemWidth > 0) graphics.item(controls.item(), x - boxWidth / 2 + 3, y - 8);
        graphics.text(font, label, x - boxWidth / 2 + 4 + itemWidth, y - 4, 0xFFF2F2F2, false);
        line(graphics, x, y + (normal.y() < 0 ? 12 : -12), at[0], at[1], 0xFF7FCDE0);
    }

    private static void line(GuiGraphicsExtractor graphics, float x0, float y0, float x1, float y1, int color) {
        int steps = (int) Math.max(Math.abs(x1 - x0), Math.abs(y1 - y0));
        for (int i = 0; i <= steps; i += 2) {
            float t = steps == 0 ? 0 : i / (float) steps;
            int x = (int) Mth.lerp(t, x0, x1);
            int y = (int) Mth.lerp(t, y0, y1);
            graphics.fill(x, y, x + 1, y + 1, color);
        }
    }

    private int timelineLeft() { return 40; }
    private int timelineRight() { return width - 40; }
    private int timelineY() { return height - 16; }

    private void drawTimeline(GuiGraphicsExtractor graphics, int mouseX, int mouseY) {
        int left = timelineLeft(), right = timelineRight(), y = timelineY();
        int length = Math.max(1, scene().length);
        graphics.fill(left, y, right, y + 3, 0xFF34343E);
        int filled = left + (right - left) * Math.min(playback.tick, length) / length;
        graphics.fill(left, y, filled, y + 3, 0xFFDDC166);
        for (int keyframe : scene().keyframes) {
            int x = left + (right - left) * keyframe / length;
            graphics.fill(x, y - 3, x + 1, y + 6, 0xFFF2F2F2);
        }
        graphics.text(font, paused ? ">" : "||", 14, y - 3, 0xFFF2F2F2, false);
        graphics.text(font, "R", width - 26, y - 3, 0xFFF2F2F2, false);
        if (scenes.size() > 1) {
            graphics.text(font, "<", 4, height / 2 - 4, 0xFF9A9AA6, false);
            graphics.text(font, ">", width - 9, height / 2 - 4, 0xFF9A9AA6, false);
        }
    }

    // ---- input ----

    @Override
    public boolean keyPressed(KeyEvent event) {
        switch (event.key()) {
            case InputConstants.KEY_T -> {
                if (!openTags()) return super.keyPressed(event);
            }
            case InputConstants.KEY_SPACE -> paused = !paused;
            case InputConstants.KEY_R -> open(index);
            case InputConstants.KEY_LEFT, InputConstants.KEY_A -> open(index - 1);
            case InputConstants.KEY_RIGHT, InputConstants.KEY_D -> open(index + 1);
            default -> {
                return super.keyPressed(event);
            }
        }
        return true;
    }

    @Override
    public boolean mouseClicked(MouseButtonEvent event, boolean doubleClick) {
        double x = event.x(), y = event.y();
        if (y >= 16 && y <= 28 && x >= width - 12 - font.width("Tags [T]") && openTags()) return true;
        if (Math.abs(y - timelineY()) <= 6 && x >= timelineLeft() && x <= timelineRight()) {
            int length = Math.max(1, scene().length);
            int target = (int) ((x - timelineLeft()) / (timelineRight() - timelineLeft()) * length);
            int keyframe = 0;
            for (int k : scene().keyframes) if (k <= target) keyframe = k;
            seek(keyframe);
            return true;
        }
        if (y >= timelineY() - 6 && x < 28) {
            paused = !paused;
            return true;
        }
        if (y >= timelineY() - 6 && x > width - 32) {
            open(index);
            return true;
        }
        if (scenes.size() > 1 && x < 14) {
            open(index - 1);
            return true;
        }
        if (scenes.size() > 1 && x > width - 14) {
            open(index + 1);
            return true;
        }
        return super.mouseClicked(event, doubleClick);
    }

    @Override
    public boolean mouseDragged(MouseButtonEvent event, double dx, double dy) {
        dragYaw = Math.clamp(dragYaw + (float) dx, -90, 90);
        dragPitch = Math.clamp(dragPitch + (float) dy, -25, 50);
        return true;
    }

    @Override
    public void onClose() {
        minecraft.gui.setScreen(parent);
    }

    private boolean openTags() {
        var tags = PonderIndex.tags(scene().id);
        if (tags.isEmpty()) return false;
        minecraft.gui.setScreen(new PonderCatalogScreen(this, tags));
        return true;
    }

    @Override
    public boolean isPauseScreen() {
        return false;
    }
}
