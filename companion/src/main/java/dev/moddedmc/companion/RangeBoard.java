package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.List;
import java.util.function.IntUnaryOperator;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;

/** Validated range and interaction target supplied by a standalone pack screen. */
record RangeBoard(String title, String action, BlockPos pos, Direction face, List<String> rows, List<String> options,
                  int min, int max, int step, int row, int value, int milestone, String suffix,
                  boolean signed, boolean nonzero, boolean bulk, List<ChassisRangePreview.Cell> preview) {
    static RangeBoard parse(JsonObject state) {
        try {
            var target = state.getAsJsonArray("target");
            if (target.size() != 3) return null;
            var pos = new BlockPos(target.get(0).getAsInt(), target.get(1).getAsInt(), target.get(2).getAsInt());
            int face = state.get("face").getAsInt();
            int min = state.get("min").getAsInt(), max = state.get("max").getAsInt();
            int step = state.get("step").getAsInt(), value = state.get("value").getAsInt();
            int row = state.get("row").getAsInt(), milestone = state.get("milestone").getAsInt();
            String title = state.get("title").getAsString(), action = state.get("action").getAsString();
            String suffix = state.get("suffix").getAsString();
            boolean signed = state.get("signed").getAsBoolean(), nonzero = state.get("nonzero").getAsBoolean();
            var rows = new ArrayList<String>();
            for (var label : state.getAsJsonArray("row_labels")) {
                String text = label.getAsString();
                if (text.length() > 64 || rows.size() >= 8) return null;
                rows.add(text);
            }
            if (face < 0 || face >= 6 || rows.isEmpty() || row < 0 || row >= rows.size()
                    || title.length() > 128 || suffix.length() > 32
                    || !action.matches("[a-z0-9_.-]+:[a-z0-9_./-]{1,128}")
                    || min > value || value > max || step <= 0 || (long) max - min > Integer.MAX_VALUE
                    || milestone < 1 || signed && rows.size() != 2) return null;
            var options = new ArrayList<String>();
            if (state.has("option_labels")) {
                var supplied = state.getAsJsonArray("option_labels");
                if (supplied.size() > 64 || !supplied.isEmpty()
                        && (min != 0 || step != 1 || rows.size() != 1 || supplied.size() != max + 1)) return null;
                for (var option : supplied) {
                    String text = option.getAsString();
                    if (text.isBlank() || text.length() > 96) return null;
                    options.add(text);
                }
            }
            boolean bulk = state.has("bulk") && state.get("bulk").getAsBoolean();
            var preview = bulk ? ChassisRangePreview.cells(state.get("range_preview"), max) : List.<ChassisRangePreview.Cell>of();
            return new RangeBoard(title, action, pos, Direction.from3DDataValue(face), List.copyOf(rows), List.copyOf(options),
                    min, max, step, row, value, milestone, suffix, signed, nonzero, bulk, preview);
        } catch (RuntimeException ignored) { return null; }
    }

    int last() { return (int)(((long)max - min + step - 1) / step); }
    int at(int index) { return (int)Math.min(max, (long)min + (long)Math.clamp(index, 0, last()) * step); }
    int initial() { return value == max ? last() : (int)(((long)value - min) / step); }
    int advance(int index, int delta, boolean coarse) {
        return (int)Math.clamp((long)index + (long)delta * (coarse ? milestone : 1), 0, last());
    }
    // The release allocates two pixels per small value, one for large ranges,
    // and inserts four pixels at every labeled milestone.
    double coordinate(int index) {
        int i = Math.clamp(index, 0, last());
        return i * (last() > 128 ? 1.0 : 2.0) + (i == 0 ? 0 : 4.0 + (i - 1) / milestone * 4.0)
                + (i % milestone == 0 ? 2 : 0);
    }
    int nearest(double fraction, boolean coarse) {
        if (last() == 0) return 0;
        int stride = coarse ? milestone : 1;
        long low = 0, high = ((long)last() + stride - 1) / stride;
        double target = Math.clamp(fraction, 0.0, 1.0) * (coordinate(last()) - coordinate(0)) + coordinate(0);
        while (low < high) {
            long mid = (low + high) / 2;
            if (coordinate((int)Math.min(last(), mid * stride)) < target) low = mid + 1;
            else high = mid;
        }
        int a = (int)Math.min(last(), low * stride), b = (int)Math.max(0, (low - 1) * stride);
        return Math.abs(coordinate(a) - target) <= Math.abs(coordinate(b) - target) ? a : b;
    }

    /** Skip milestones sharing the skipped screen pixels instead of iterating the value range. */
    long nextVisibleMilestone(long previous, int leftmostPixel, IntUnaryOperator screenX) {
        long low = previous + 1, high = (long)last() / milestone + 1;
        while (low < high) {
            long mid = (low + high) / 2;
            if (screenX.applyAsInt((int)(mid * milestone)) < leftmostPixel) low = mid + 1;
            else high = mid;
        }
        return low;
    }

    String format(int selectedRow, int index) {
        if (!options.isEmpty()) return options.get(Math.clamp(index, 0, options.size() - 1));
        int n = at(index);
        if (nonzero && n == 0) n = Math.min(max, step);
        return n + (signed ? " " + rows.get(selectedRow) : suffix);
    }
}
