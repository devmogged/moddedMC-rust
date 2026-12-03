package dev.moddedmc.testkit;

import net.fabricmc.api.ClientModInitializer;
import org.apache.logging.log4j.Level;
import org.apache.logging.log4j.LogManager;
import org.apache.logging.log4j.core.LogEvent;
import org.apache.logging.log4j.core.Logger;
import org.apache.logging.log4j.core.appender.AbstractAppender;
import java.util.Locale;

/** Capture renderer/reload diagnostics from startup, before the first control request. */
public final class RenderLog implements ClientModInitializer {
    @Override public void onInitializeClient() {
        if (!Observations.ENABLED) return;
        var appender = new AbstractAppender("moddedmc-testkit-render-log", null, null, true, null) {
            @Override public void append(LogEvent event) {
                if (!event.getLevel().isMoreSpecificThan(Level.WARN)) return;
                String message = event.getMessage().getFormattedMessage();
                String lower = message.toLowerCase(Locale.ROOT);
                String logger = event.getLoggerName().toLowerCase(Locale.ROOT);
                boolean error = event.getLevel().isMoreSpecificThan(Level.ERROR);
                boolean rendering = logger.contains(".renderer.") || logger.contains(".resources.model.")
                    || logger.contains(".resources.server.") || logger.contains(".companion.")
                    || logger.contains(".texture.") || event.getThreadName().equals("Render thread");
                boolean failedAsset = lower.contains("missing model") || lower.contains("missing texture")
                    || lower.contains("missing sprite") || lower.contains("unable to load model")
                    || lower.contains("failed to load model") || lower.contains("failed to bake")
                    || lower.contains("failed to reload") || lower.contains("resource reload failed")
                    || lower.contains("error rendering") || lower.contains("couldn't render")
                    || lower.contains("failed to render");
                if ((error && rendering) || failedAsset)
                    Observations.renderError(event.getLevel() + " " + event.getLoggerName() + ": " + message);
            }
        };
        appender.start();
        if (LogManager.getRootLogger() instanceof Logger root) {
            root.addAppender(appender);
            Observations.renderLogInstalled();
        }
    }
}
