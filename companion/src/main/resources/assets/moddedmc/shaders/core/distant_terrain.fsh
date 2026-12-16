#version 330
#extension GL_ARB_separate_shader_objects : require

#include <minecraft:dynamictransforms.glsl>
#include <minecraft:fog.glsl>

layout(location = 0) in vec4 vertexColor;
layout(location = 1) in float horizDist;

layout(location = 0) out vec4 fragColor;

void main() {
    float light = vertexColor.a < 0.5 ? 1.0 : ColorModulator.z;
    vec3 lit = vertexColor.rgb * light;
    float fogFactor = smoothstep(ColorModulator.x, ColorModulator.y, horizDist);
    vec3 shaded = mix(lit, FogColor.rgb, clamp(fogFactor * FogColor.a, 0.0, 1.0));
    fragColor = vec4(shaded, 1.0);
}
