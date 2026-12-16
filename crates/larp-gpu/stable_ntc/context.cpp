// SPDX-License-Identifier: GPL-3.0-or-later
#include "context.hpp"
#include <libntc/shaders/Bindings.h>
#include <cstring>
#include <vector>

namespace abcent::stable {
namespace {
    constexpr size_t kMaxNtexBytes=size_t(512)<<20;
    constexpr size_t kMaxShaderBytes=size_t(4)<<20;
    bool shape_ok(const Shape& s) noexcept {
        if (!s.width || !s.height || s.width>16384 || s.height>16384
            || !s.mips || s.mip>=s.mips || s.slot>0x7fffffffu) return false;
        uint32_t dim=s.width>s.height ? s.width : s.height;
        uint32_t levels=0;
        do { ++levels; } while (dim>>=1);
        return s.mips<=levels;
    }
    struct ReadStream {
        ntc::IContext& context;
        ntc::IStream* value=nullptr;
        ~ReadStream() noexcept { if (value) context.CloseMemory(value); }
    };
    struct Metadata {
        ntc::IContext& context;
        ntc::ITextureSetMetadata* value=nullptr;
        ~Metadata() noexcept { if (value) context.DestroyTextureSetMetadata(value); }
    };
    Code send_upload(ntc::IContext& ctx, ntc::ITextureSetMetadata& meta,
        const uint8_t* file, size_t size, Receive receive, void* target) {
        constexpr size_t latent_cap=size_t(64)<<20;
        constexpr size_t weight_cap=size_t(4)<<20;
        const auto d=meta.GetLatentTextureDesc();
        if (!receive || !target || d.width<=0 || d.width>16384 || d.height<=0 || d.height>16384
            || d.arraySize<=0 || d.arraySize>2048 || d.mipLevels<=0 || d.mipLevels>15
            || d.arraySize*d.mipLevels>4096) return Code::Input;
        const Piece declare{0,0,uint32_t(d.width),uint32_t(d.height),0,
            uint32_t(d.arraySize),uint32_t(d.mipLevels),0,nullptr,0};
        if (receive(target,&declare)!=1) return Code::Input;
        const void* weights=nullptr;
        size_t length=0,converted=0;
        if (meta.GetInferenceWeights(kWeight,&weights,&length,&converted)!=ntc::Status::Ok
            || !weights || length<4 || length>weight_cap || length%4!=0 || converted!=0)
            return Code::Weights;
        const Piece weight{1,0,0,0,0,0,0,0,weights,length};
        if (receive(target,&weight)!=1) return Code::Weights;
        for (int layer=0;layer<d.arraySize;++layer) {
            for (int mip=0;mip<d.mipLevels;++mip) {
                ntc::LatentTextureFootprint plane{};
                if (meta.GetLatentTextureFootprint(mip,layer,plane)!=ntc::Status::Ok)
                    return Code::Metadata;
                const int w=d.width>>mip ? d.width>>mip : 1;
                const int h=d.height>>mip ? d.height>>mip : 1;
                const auto& buf=plane.buffer;
                const auto off=buf.rangeInStream.offset, n=buf.rangeInStream.size;
                const auto raw=buf.uncompressedSize;
                if (plane.width!=w || plane.height!=h || plane.rowPitch<size_t(2*w)
                    || plane.rowPitch>latent_cap || off>size || !n || n>size-off
                    || raw>latent_cap || size_t(h-1)*plane.rowPitch+size_t(2*w)>raw)
                    return Code::Metadata;
                const auto* payload=file+size_t(off);
                std::vector<uint8_t> inflated;
                if (buf.compressionType==ntc::CompressionType::None) {
                    if (raw!=n) return Code::Metadata;
                } else if (buf.compressionType==ntc::CompressionType::GDeflate) {
                    inflated.resize(size_t(raw));
                    if (ctx.DecompressBuffer(buf.compressionType,payload,size_t(n),inflated.data(),
                                             inflated.size(),buf.uncompressedCrc32)!=ntc::Status::Ok)
                        return Code::Metadata;
                    payload=inflated.data();
                } else return Code::Metadata;
                const Piece next{2,uint32_t(layer*d.mipLevels+mip),uint32_t(w),uint32_t(h),
                    uint32_t(plane.rowPitch),0,0,0,payload,size_t(raw)};
                // Receive copies verified active rows before this slice ceases to exist.
                if (receive(target,&next)!=1) return Code::Input;
            }
        }
        return Code::Ok;
    }
    enum class Profile { Title
#if defined(ABCENT_STABLE620_LF1024)
        , OwnedLf1024A
#endif
    };
    Code describe(void* device, const Exports& exports, const Shape& s,
                  const void* bytes, size_t size, PassView& out, Receive receive=nullptr, void* target=nullptr,
                  Profile profile=Profile::Title) {
        if (!bytes || !size || size>kMaxNtexBytes || !shape_ok(s)) return Code::Input;
#if defined(ABCENT_STABLE620_LF1024)
        const bool lf1024=profile==Profile::OwnedLf1024A;
        if (lf1024 && (s.width!=1024 || s.height!=1024 || s.mips!=1
            || s.mip!=0 || s.slot!=0 || size!=348332)) return Code::Input;
#else
        (void)profile;
#endif
        Context owned(exports);
        const auto started=owned.open(device);
        if (started!=Code::Ok) return started;
        auto& context=*owned.get();
        if (context.IsCooperativeVectorSupported()) return Code::WrongAbi;
        ReadStream stream{context};
        if (context.OpenReadOnlyMemory(bytes,size,&stream.value)!=ntc::Status::Ok
            || !stream.value) return Code::Input;
        Metadata metadata{context};
        if (context.CreateTextureSetMetadataFromStream(stream.value,&metadata.value)!=ntc::Status::Ok
            || !metadata.value) return Code::Metadata;
        const auto& desc=metadata.value->GetDesc();
        const int count=metadata.value->GetTextureCount();
        if (desc.width!=int(s.width) || desc.height!=int(s.height) || desc.mips!=int(s.mips)
            || count<=0 || s.slot>=uint32_t(count)) return Code::Metadata;
        const auto* texture=metadata.value->GetTexture(int(s.slot));
        const char* name=texture ? texture->GetName() : nullptr;
        constexpr char title_role[]="linear_roughness_R8";
        if (!name) return Code::Metadata;
#if defined(ABCENT_STABLE620_LF1024)
        constexpr char lf1024_role[]="roughness|ntcsem:Roughness:0:1";
        if (lf1024) {
            if (count!=1 || desc.channels!=2
                || std::strncmp(name,lf1024_role,sizeof(lf1024_role))!=0) return Code::Metadata;
        } else
#endif
        if (std::strncmp(name,title_role,sizeof(title_role))!=0) return Code::Metadata;
        if (texture->GetRgbColorSpace()!=ntc::ColorSpace::Linear
            || texture->GetChannelFormat()!=ntc::ChannelFormat::UNORM8) return Code::Metadata;
        int offset=0, channels=0;
        texture->GetChannels(offset,channels);
        if (offset<0 || offset>=desc.channels || channels!=1) return Code::Metadata;
#if defined(ABCENT_STABLE620_LF1024)
        if (lf1024 && offset!=0) return Code::Metadata;
#endif
        if (!metadata.value->IsInferenceWeightTypeSupported(kWeight)) return Code::Weights;
        ntc::OutputTextureDesc mapping{};
        mapping.descriptorIndex=0;
        mapping.firstChannel=offset;
        mapping.numChannels=1;
        mapping.rgbColorSpace=mapping.alphaColorSpace=ntc::ColorSpace::Linear;
        ntc::MakeDecompressionComputePassParameters request{};
        request.textureSetMetadata=metadata.value;
        request.weightType=kWeight;
        request.mipLevel=int(s.mip);
        request.pOutputTextures=&mapping;
        request.numOutputTextures=1;
        ntc::ComputePassDesc pass{};
        if (context.MakeDecompressionComputePass(request,&pass)!=ntc::Status::Ok
            || !pass.computeShader || pass.computeShaderSize<4 || pass.computeShaderSize>kMaxShaderBytes
            || std::memcmp(pass.computeShader,"DXBC",4)!=0
            || !pass.constantBufferSize || pass.constantBufferSize>sizeof(out.constants)
            || pass.dispatchWidth<=0 || pass.dispatchHeight<=0
            || pass.dispatchWidth>65535 || pass.dispatchHeight>65535) return Code::Shader;
        if (receive) {
            const auto code=send_upload(context,*metadata.value,static_cast<const uint8_t*>(bytes),
                                        size,receive,target);
            if (code!=Code::Ok) return code;
        }
        out.dxil=pass.computeShader;
        out.bytes=uint32_t(pass.computeShaderSize);
        out.constant_bytes=uint32_t(pass.constantBufferSize);
        out.groups_x=uint32_t(pass.dispatchWidth);
        out.groups_y=uint32_t(pass.dispatchHeight);
        std::memcpy(out.constants,pass.constantBufferData,pass.constantBufferSize);
        return Code::Ok;
    }
}
}

extern "C" uint32_t abcent_ntc620_describe(void* device,
    const abcent::stable::Exports* lib, const abcent::stable::Shape* shape,
    const void* bytes, size_t size, abcent::stable::PassView* out) noexcept {
    using namespace abcent::stable;
    if (!out) return uint32_t(Code::Input);
    *out={};
    if (!lib || !shape) return uint32_t(Code::Input);
    try {
        return uint32_t(describe(device,*lib,*shape,bytes,size,*out));
    } catch (...) {
        *out={};
        return uint32_t(Code::Unavailable);
    }
}

extern "C" uint32_t abcent_ntc620_describe_owned(void* device,
    const abcent::stable::Exports* lib, const abcent::stable::Shape* shape,
    const void* bytes, size_t size, abcent::stable::PassView* out,
    abcent::stable::Receive receive, void* target) noexcept {
    using namespace abcent::stable;
    if (!out) return uint32_t(Code::Input);
    *out={};
    if (!lib || !shape || !receive || !target) return uint32_t(Code::Input);
    try {
        return uint32_t(describe(device,*lib,*shape,bytes,size,*out,receive,target));
    } catch (...) {
        *out={};
        return uint32_t(Code::Unavailable);
    }
}

#if defined(ABCENT_STABLE620_LF1024)
extern "C" uint32_t abcent_ntc620_lf1024_describe(void* device,
    const abcent::stable::Exports* lib, const abcent::stable::Shape* shape,
    const void* bytes, size_t size, abcent::stable::PassView* out) noexcept {
    using namespace abcent::stable;
    if (!out) return uint32_t(Code::Input);
    *out={};
    if (!lib || !shape) return uint32_t(Code::Input);
    try {
        return uint32_t(describe(device,*lib,*shape,bytes,size,*out,nullptr,nullptr,Profile::OwnedLf1024A));
    } catch (...) {
        *out={};
        return uint32_t(Code::Unavailable);
    }
}
extern "C" uint32_t abcent_ntc620_lf1024_describe_owned(void* device,
    const abcent::stable::Exports* lib, const abcent::stable::Shape* shape,
    const void* bytes, size_t size, abcent::stable::PassView* out,
    abcent::stable::Receive receive, void* target) noexcept {
    using namespace abcent::stable;
    if (!out) return uint32_t(Code::Input);
    *out={};
    if (!lib || !shape || !receive || !target) return uint32_t(Code::Input);
    try {
        return uint32_t(describe(device,*lib,*shape,bytes,size,*out,receive,target,Profile::OwnedLf1024A));
    } catch (...) {
        *out={};
        return uint32_t(Code::Unavailable);
    }
}
#endif

extern "C" uint32_t abcent_ntc620_bc4_pass(void* device,
    const abcent::stable::Exports* lib, uint32_t width, uint32_t height,
    abcent::stable::PassView* out) noexcept {
    using namespace abcent::stable;
    static_assert(NTC_BINDING_BC_CONSTANT_BUFFER==0 && NTC_BINDING_BC_INPUT_TEXTURE==1
                  && NTC_BINDING_BC_OUTPUT_TEXTURE==3);
    if (!out) return uint32_t(Code::Input);
    *out={};
    if (!lib || width<4 || height<4 || width>8192 || height>8192 || width%4 || height%4)
        return uint32_t(Code::Input);
    try {
        Context owned(*lib);
        const auto started=owned.open(device);
        if (started!=Code::Ok) return uint32_t(started);
        auto& ctx=*owned.get();
        if (ctx.IsCooperativeVectorSupported()) return uint32_t(Code::WrongAbi);
        ntc::MakeBlockCompressionComputePassParameters p{};
        p.srcRect={0,0,int(width),int(height)};
        p.dstOffsetInBlocks={0,0};
        p.dstFormat=ntc::BlockCompressedFormat::BC4;
        p.modeBufferSource=ntc::BlockCompressionModeBufferSource::None;
        ntc::ComputePassDesc bc{};
        if (ctx.MakeBlockCompressionComputePass(p,&bc)!=ntc::Status::Ok
            || !bc.computeShader || bc.computeShaderSize<4 || bc.computeShaderSize>(4u<<20)
            || std::memcmp(bc.computeShader,"DXBC",4)!=0
            || !bc.constantBufferSize || bc.constantBufferSize>sizeof(out->constants)
            || bc.dispatchWidth<=0 || bc.dispatchHeight<=0
            || uint32_t(bc.dispatchWidth)>width/4 || uint32_t(bc.dispatchHeight)>height/4)
            return uint32_t(Code::Shader);
        out->dxil=bc.computeShader;
        out->bytes=uint32_t(bc.computeShaderSize);
        out->constant_bytes=uint32_t(bc.constantBufferSize);
        out->groups_x=uint32_t(bc.dispatchWidth);
        out->groups_y=uint32_t(bc.dispatchHeight);
        std::memcpy(out->constants,bc.constantBufferData,bc.constantBufferSize);
        return uint32_t(Code::Ok);
    } catch (...) {
        *out={};
        return uint32_t(Code::Unavailable);
    }
}
