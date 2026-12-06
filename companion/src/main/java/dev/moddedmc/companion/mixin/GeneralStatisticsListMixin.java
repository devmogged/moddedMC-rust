package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.NamedStatistics;
import dev.moddedmc.companion.NamedStatistics.Row;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.ObjectSelectionList;
import net.minecraft.client.gui.screens.achievement.StatsScreen;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(targets = "net.minecraft.client.gui.screens.achievement.StatsScreen$GeneralStatisticsList")
abstract class GeneralStatisticsListMixin extends ObjectSelectionList<Row> {
    @Unique private StatsScreen moddedmc$screen;
    @Unique private Map<String, Integer> moddedmc$counts = Map.of();
    @Unique private final List<Row> moddedmc$rows = new ArrayList<>();

    private GeneralStatisticsListMixin(Minecraft client, int width, int height, int top, int rowHeight) {
        super(client, width, height, top, rowHeight);
    }

    @Inject(method = "<init>", at = @At("RETURN"))
    private void moddedmc$rememberScreen(StatsScreen screen, Minecraft client, CallbackInfo ci) {
        moddedmc$screen = screen;
    }

    @Inject(method = "extractListBackground", at = @At("HEAD"))
    private void moddedmc$refreshNamedRows(GuiGraphicsExtractor graphics, CallbackInfo ci) {
        var counts = NamedStatistics.snapshot(moddedmc$screen);
        if (counts == moddedmc$counts) return;
        moddedmc$counts = counts;
        moddedmc$rows.forEach(this::removeEntry);
        moddedmc$rows.clear();
        counts.forEach((id, count) -> {
            var row = new Row(moddedmc$screen.getFont(), id, count);
            moddedmc$rows.add(row);
            addEntry(row);
        });
    }
}
