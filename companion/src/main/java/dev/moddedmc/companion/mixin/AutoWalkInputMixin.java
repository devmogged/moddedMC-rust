package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.AutoWalk;
import net.minecraft.client.player.ClientInput;
import net.minecraft.client.player.KeyboardInput;
import net.minecraft.world.entity.player.Input;
import net.minecraft.world.phys.Vec2;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(KeyboardInput.class)
abstract class AutoWalkInputMixin extends ClientInput {
    @Inject(method = "tick", at = @At("TAIL"))
    private void moddedmc$autoWalk(CallbackInfo ci) {
        if (!AutoWalk.forward(keyPresses.forward())) return;
        var input = keyPresses;
        keyPresses = new Input(true, input.backward(), input.left(), input.right(),
                input.jump(), input.shift(), input.sprint());
        moveVector = new Vec2(Math.signum(moveVector.x), 1).normalized();
    }
}
