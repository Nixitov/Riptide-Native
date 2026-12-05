// DXC 1.8.2502.11, dxc.exe --version: 1.8 (1.8.2502.11)
// dxc.exe -T vs_6_0 -E vs_main -Fo gpu_descriptor_table_vs.dxil gpu_descriptor_table.hlsl
// dxc.exe -T ps_6_0 -E ps_main -Fo gpu_descriptor_table_ps.dxil gpu_descriptor_table.hlsl

Texture2D<float4> scene : register(t0);
SamplerState scene_sampler : register(s0);

float4 vs_main(uint id : SV_VertexID) : SV_Position
{
    // One oversized triangle covers the 64x64 viewport. The order is the same
    // clockwise screen-space winding as the root-constant draw fixture.
    float2 position = float2(id == 1 ? 3.0 : -1.0, id == 2 ? -3.0 : 1.0);
    return float4(position, 0.0, 1.0);
}

float4 ps_main(float4 position : SV_Position) : SV_Target0
{
    // The fragment position is a pixel centre (x + 0.5); the 2x2 texture
    // splits at pixel 32, not at a sample point.
    float2 uv = position.xy / 64.0;
    return scene.SampleLevel(scene_sampler, uv, 0.0);
}
