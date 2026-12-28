package dev.moddedmc.testkit.reference;

import org.joml.Quaternionf;

record KineticSample(String block, String model, String renderer, long frame, float seconds,
                     float degreesPerSecond, Quaternionf rotation) {}
