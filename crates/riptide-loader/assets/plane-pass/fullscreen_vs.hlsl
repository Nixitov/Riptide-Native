// Diagnostic only: a host-authored fullscreen triangle for
// RIPTIDE_COMPOSITE_FIXED_VS=1. It reads no vertex buffer and no constant
// buffer, so a red composite that appears with it and not with the title's
// vertex shader isolates the vertex stage (inputs/constants) from the
// fixed-function state. Not game data.
struct VsOut {
    float4 position : SV_Position;
};

VsOut main(uint id : SV_VertexID) {
    float2 corner = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    VsOut result;
    result.position = float4(corner, 0.0, 1.0);
    return result;
}
