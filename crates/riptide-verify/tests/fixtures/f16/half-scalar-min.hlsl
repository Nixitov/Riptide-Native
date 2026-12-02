RWByteAddressBuffer Output : register(u0);
ByteAddressBuffer Input : register(t0);
[numthreads(1,1,1)] export void main() {
    half a = asfloat16((uint16_t)Input.Load(0));
    half b = asfloat16((uint16_t)Input.Load(4));
    half result = min(a, b);
    Output.Store(0, (uint)asuint16(result));
}
