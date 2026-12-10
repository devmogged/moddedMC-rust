#version 330
#extension GL_ARB_separate_shader_objects : require

uniform sampler2D InSampler;
layout(std140) uniform SamplerInfo { vec2 OutSize; vec2 InSize; };
layout(location = 0) in vec2 texCoord;
layout(location = 0) out vec4 fragColor;

vec4 direction(vec4 value) {
    float magnitude = length(value);
    return magnitude > 0.0 ? value / magnitude : vec4(0.0);
}

void main() {
    vec2 texel = 1.0 / InSize;
    vec4 center = texture(InSampler, texCoord);
    vec4 normal = direction(center);
    vec4 up = direction(texture(InSampler, texCoord - vec2(0.0, texel.y)));
    vec4 down = direction(texture(InSampler, texCoord + vec2(0.0, texel.y)));
    vec4 left = direction(texture(InSampler, texCoord - vec2(texel.x, 0.0)));
    vec4 right = direction(texture(InSampler, texCoord + vec2(texel.x, 0.0)));
    float intensity = clamp(1.0 + 64.0 * dot(normal, up - down + right - left), 0.5, 2.0);
    fragColor = vec4(center.rgb * intensity, 1.0);
}
