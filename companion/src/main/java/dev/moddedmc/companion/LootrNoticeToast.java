package dev.moddedmc.companion;

import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.toasts.Toast;
import net.minecraft.client.gui.components.toasts.ToastManager;
import net.minecraft.client.renderer.RenderPipelines;
import net.minecraft.client.renderer.Sheets;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.util.FormattedCharSequence;

/** Release-style refresh and decay notifications, with a stock fallback. */
final class LootrNoticeToast implements Toast {
    private static final Identifier BACKGROUND = Identifier.fromNamespaceAndPath("lootr", "toast/container_alert");
    private final Identifier icon;
    private final List<FormattedCharSequence> lines = new ArrayList<>();
    private Visibility visibility = Visibility.HIDE;

    static boolean show(Minecraft client, String status, long seconds) {
        if (!status.matches("(decay|refresh)\\.(start|ongoing|complete)")) return false;
        String kind = status.substring(0, status.indexOf('.'));
        if (LootrArt.texture(Sheets.GUI_SHEET, "toast/container_alert") == null
                || LootrArt.texture(Sheets.GUI_SHEET, "toast/" + kind) == null) return false;
        client.gui.toastManager().addToast(new LootrNoticeToast(client.font, kind, status, seconds));
        return true;
    }

    private LootrNoticeToast(Font font, String kind, String status, long seconds) {
        icon = Identifier.fromNamespaceAndPath("lootr", "toast/" + kind);
        lines.addAll(font.split(Component.translatable("lootr.toast." + status).withColor(-11534256), 126));
        if (!status.endsWith(".complete")) {
            lines.addAll(font.split(Component.translatable("lootr.toast." + kind + ".message", seconds), 126));
        } else if (kind.equals("refresh")) {
            lines.addAll(font.split(Component.translatable("lootr.toast.refresh.complete_message"), 126));
        }
    }

    @Override public Visibility getWantedVisibility() { return visibility; }

    @Override public void update(ToastManager manager, long visibleMs) {
        visibility = visibleMs >= 3200 * manager.getNotificationDisplayTimeMultiplier()
                ? Visibility.HIDE : Visibility.SHOW;
    }

    @Override public int height() { return 10 + Math.max(2, lines.size()) * 11; }

    @Override public void extractRenderState(GuiGraphicsExtractor graphics, Font font, long visibleMs) {
        graphics.blitSprite(RenderPipelines.GUI_TEXTURED, BACKGROUND, 0, 0, width(), height());
        graphics.blitSprite(RenderPipelines.GUI_TEXTURED, icon, 6, 6, 20, 20);
        int top = 7 + (Math.max(2, lines.size()) - lines.size()) * 11 / 2;
        for (int i = 0; i < lines.size(); i++) {
            graphics.text(font, lines.get(i), 30, top + i * 11, 0xff000000, false);
        }
    }
}
