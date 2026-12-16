// SPDX-License-Identifier: GPL-3.0-or-later
// Private native witness for two exact BC4_UNORM resources. Not a game shader.
#ifndef ABCENT_PRIVATE_STABLE620_PAIR
#error The sampler witness may only be built for the private isolated runner.
#endif
Texture2D<float> Original : register(t0, space29);
Texture2D<float> Candidate : register(t1, space29);
RWByteAddressBuffer Out : register(u0, space29);
SamplerState PointClamp : register(s0, space29);
SamplerState LinearClamp : register(s1, space29);
cbuffer SampleControl : register(b0, space29) {
    uint Width, Height, EdgeX, Y;
    uint Nonce, Abi, Reserved0, Reserved1;
};
static const uint ABI=0x41534332u;
static const uint MIX=0x6d8fa1bbu;
[numthreads(4,1,1)]
void Main(uint3 id : SV_DispatchThreadID) {
    if (id.x>=4 || any(id.yz!=0) || Abi!=ABI || Nonce==0 || (Reserved0|Reserved1)!=0
        || Width<8 || Height<4 || EdgeX>=Width-1 || Y>=Height || (EdgeX&3u)!=3u) return;
    float x=(id.x==0)?float(EdgeX):((id.x==1)?float(EdgeX+1):((id.x==2)?float(EdgeX)+0.25f:-0.5f));
    float2 uv=(float2(x,float(Y))+0.5f)/float2(Width,Height);
    float a,b;
    [branch] if(id.x<2) {
        a=Original.SampleLevel(PointClamp,uv,0.0f);
        b=Candidate.SampleLevel(PointClamp,uv,0.0f);
    } else {
        a=Original.SampleLevel(LinearClamp,uv,0.0f);
        b=Candidate.SampleLevel(LinearClamp,uv,0.0f);
    }
    uint o=asuint(a), c=asuint(b);
    uint tag=o^((c<<13)|(c>>19))^id.x^Nonce^MIX;
    Out.Store4(id.x*16,uint4(o,c,id.x,tag));
}
