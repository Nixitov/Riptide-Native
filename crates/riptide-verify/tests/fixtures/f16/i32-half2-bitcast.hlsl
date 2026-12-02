RWByteAddressBuffer Output : register(u0);
ByteAddressBuffer Input : register(t0);
[numthreads(1,1,1)] export void main() {
    int packed = asint(Input.Load(0));
    uint bits = asuint(packed);
    uint16_t2 lanes = uint16_t2((uint16_t)bits, (uint16_t)(bits >> 16));
    half2 values = asfloat16(lanes);
    uint packedOther = Input.Load(4);
    half2 other = asfloat16(uint16_t2((uint16_t)packedOther, (uint16_t)(packedOther >> 16)));
    half2 minimum = min(values, other);
    uint16_t2 result = asuint16(minimum);
    int roundtrip = asint((uint)result.x | ((uint)result.y << 16));
    Output.Store(0, asuint(roundtrip));
}
