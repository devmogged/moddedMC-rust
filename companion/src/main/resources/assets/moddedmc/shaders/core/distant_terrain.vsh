#version 330
#extension GL_ARB_separate_shader_objects : require

#include <minecraft:projection.glsl>
#include <minecraft:dynamictransforms.glsl>

layout(location = 0) in vec3 Position;
layout(location = 1) in vec4 Color;

layout(location = 0) out vec4 vertexColor;
layout(location = 1) out float horizDist;

void main() {
    vec3 relPos = Position + ModelOffset;
    gl_Position = ProjMat * ModelViewMat * vec4(relPos, 1.0);
    vertexColor = Color;
    horizDist = length(relPos.xz);
}
