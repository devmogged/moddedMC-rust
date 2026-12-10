#version 330
#extension GL_ARB_separate_shader_objects : require

#include <minecraft:dynamictransforms.glsl>
uniform sampler2D Sampler0;
layout(location = 0) in vec4 vertexColor;
layout(location = 1) in vec2 texCoord0;
layout(location = 0) out vec4 fragColor;

void main() {
    float opacity = texture(Sampler0, texCoord0).a * vertexColor.a;
    if (opacity == 0.0) discard;
    fragColor = vec4(vertexColor.rgb * 2.0, opacity) * ColorModulator;
}
