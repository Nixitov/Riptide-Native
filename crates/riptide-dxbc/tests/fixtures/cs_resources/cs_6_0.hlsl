Texture2D<float> source[2] : register(t3, space2);
SamplerState source_sampler : register(s1, space2);
RWStructuredBuffer<uint> output_buffer : register(u2, space3);
cbuffer Parameters : register(b7, space1) {
    uint offset;
};

[numthreads(4, 2, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    float value = source[1].SampleLevel(source_sampler, float2(id.xy), 0.0);
    output_buffer[id.x] = (uint)value + offset;
}
