// DXC v1.10.2611, dxc.exe --version: 1.10.2611.19 (b6a4228f9)
// dxc.exe -T vs_6_0 -E main -Fo gpu_pso_vs.dxil gpu_pso_vs.hlsl
float4 main(uint id : SV_VertexID) : SV_Position
{
    float2 xy = float2((id << 1) & 2, id & 2);
    return float4(xy * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}
