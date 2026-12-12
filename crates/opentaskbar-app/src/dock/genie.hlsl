cbuffer Warp : register(b0) {
    float4 source;
    float2 target;
    float progress;
    float edge;
    float dpi;
    float3 _pad;
};

Texture2D<float4> snapshot : register(t0);
SamplerState linearClamp : register(s0);

float4 vertex(uint id : SV_VertexID) : SV_Position {
    return float4(id == 1 ? 3.0 : -1.0, id == 2 ? -3.0 : 1.0, 0.0, 1.0);
}

float4 pixel(float4 position : SV_Position) : SV_Target {
    bool vertical = edge == 0.0;
    bool nearIsLow = edge == 1.0;
    float2 pixelPosition = vertical ? position.xy : position.yx;
    float2 destination = vertical ? target : target.yx;
    float2 low = vertical ? source.xy : source.yx;
    float2 high = vertical ? source.zw : source.wz;
    float nearAxial = nearIsLow ? low.y : high.y;
    float farAxial = nearIsLow ? high.y : low.y;

    float direction = nearIsLow ? -1.0 : 1.0;
    // Reach the icon before the far edge has travelled far. The second movement
    // draws the window through the stationary funnel, so the neck stays at the icon.
    float reach = smoothstep(0.0, 0.43, progress);
    float drawIn = smoothstep(0.23, 1.0, progress);
    float mouth = lerp(nearAxial, destination.y, reach);
    float fullSpan = max(direction * (mouth - farAxial), 1.0);
    float span = max(fullSpan * (1.0 - drawIn), 0.5);
    float axialDistance = direction * (mouth - pixelPosition.y);
    float along = axialDistance / span;

    // Use a fixed distance field rather than the current texture position. This
    // keeps the S-curve in place while successive rows of the window pass through.
    float pinch = reach * (1.0 - smoothstep(0.0, 1.0, axialDistance / fullSpan));
    float scale = max(dpi, 0.5);
    float mouthHalf = lerp(clamp((high.x - low.x) * 0.045, 5.0 * scale, 19.0 * scale), 0.5 * scale,
                           smoothstep(0.84, 1.0, progress));
    float acrossLow = lerp(low.x, destination.x - mouthHalf, pinch);
    float acrossHigh = lerp(high.x, destination.x + mouthHalf, pinch);
    float across = (pixelPosition.x - acrossLow) / (acrossHigh - acrossLow);
    if (along < 0.0 || along > 1.0 || across < 0.0 || across > 1.0) discard;

    float axialUv = nearIsLow ? along : 1.0 - along;
    float2 uv = vertical ? float2(across, axialUv) : float2(axialUv, across);
    return snapshot.Sample(linearClamp, uv) * (1.0 - smoothstep(0.94, 1.0, progress));
}
