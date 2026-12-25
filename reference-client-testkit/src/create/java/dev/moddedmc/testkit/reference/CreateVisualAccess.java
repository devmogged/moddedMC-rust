package dev.moddedmc.testkit.reference;

import com.simibubi.create.content.kinetics.base.RotatingInstance;
import dev.engine_room.flywheel.api.model.Model;

/** The actual model and instance used by the pinned Create visual. */
public interface CreateVisualAccess {
    Model testkit$model();
    RotatingInstance testkit$instance();
}
