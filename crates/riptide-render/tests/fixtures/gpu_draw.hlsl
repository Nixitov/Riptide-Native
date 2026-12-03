// DXC v1.10.2611, dxc.exe --version: 1.10.2611.19 (b6a4228f9)
// dxc.exe -T vs_6_0 -E vs_main -Fo gpu_draw_vs.dxil gpu_draw.hlsl
// dxc.exe -T ps_6_0 -E ps_main -Fo gpu_draw_ps.dxil gpu_draw.hlsl

float4 vs_main(uint id : SV_VertexID) : SV_Position
{
    // Indices 1, 2, 3 give (8,8), (40,8), (8,32) in the 64x64 viewport.
    return float4(id == 2 ? 0.25 : -0.75, id == 3 ? 0.0 : 0.75, 0.0, 1.0);
}

cbuffer DrawColor : register(b0)
{
    uint rgba;
};

float4 ps_main() : SV_Target0
{
    return float4((rgba >> uint4(0, 8, 16, 24)) & 255) / 255.0;
}
