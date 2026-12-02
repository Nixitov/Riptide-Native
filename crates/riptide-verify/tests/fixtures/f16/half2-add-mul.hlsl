RWByteAddressBuffer Output : register(u0);
ByteAddressBuffer Input : register(t0);
[numthreads(1,1,1)] export void main() {
    uint packedA = Input.Load(0);
    uint packedB = Input.Load(4);
    half2 a = asfloat16(uint16_t2((uint16_t)packedA, (uint16_t)(packedA >> 16)));
    half2 b = asfloat16(uint16_t2((uint16_t)packedB, (uint16_t)(packedB >> 16)));
    half2 sum = a + b;
    half2 product = a * b;
    uint16_t2 sumBits = asuint16(sum);
    uint16_t2 productBits = asuint16(product);
    Output.Store(0, (uint)sumBits.x | ((uint)sumBits.y << 16));
    Output.Store(4, (uint)productBits.x | ((uint)productBits.y << 16));
}
