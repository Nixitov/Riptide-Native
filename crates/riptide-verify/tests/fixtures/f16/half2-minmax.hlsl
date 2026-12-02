RWByteAddressBuffer Output : register(u0);
ByteAddressBuffer Input : register(t0);
[numthreads(1,1,1)] export void main() {
    uint packedA = Input.Load(0);
    uint packedB = Input.Load(4);
    half2 a = asfloat16(uint16_t2((uint16_t)packedA, (uint16_t)(packedA >> 16)));
    half2 b = asfloat16(uint16_t2((uint16_t)packedB, (uint16_t)(packedB >> 16)));
    half2 lo = min(a, b);
    half2 hi = max(a, b);
    uint16_t2 loBits = asuint16(lo);
    uint16_t2 hiBits = asuint16(hi);
    Output.Store(0, (uint)loBits.x | ((uint)loBits.y << 16));
    Output.Store(4, (uint)hiBits.x | ((uint)hiBits.y << 16));
}
