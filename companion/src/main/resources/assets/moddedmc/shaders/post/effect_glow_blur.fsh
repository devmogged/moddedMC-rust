#version 330
#extension GL_ARB_separate_shader_objects : require

uniform sampler2D InSampler;
layout(std140) uniform SamplerInfo { vec2 OutSize; vec2 InSize; };
layout(std140) uniform BlurConfig { vec2 Direction; };
layout(location = 0) in vec2 texCoord;
layout(location = 0) out vec4 fragColor;

void main() {
    vec2 stepUV = Direction / InSize;
    // Pair adjacent texels using bilinear sampling; 32 pairs plus the final texel.
    vec4 sum = texture(InSampler, texCoord + stepUV * 32.0) * 0.5;
    for (int pair = 0; pair < 32; ++pair) {
        sum += texture(InSampler, texCoord + stepUV * (-31.5 + 2.0 * float(pair)));
    }
    // The legacy bloom averages RGB but accumulates alpha, clamped by the target.
    fragColor = vec4(sum.rgb / 32.5, sum.a * 2.0);
}
