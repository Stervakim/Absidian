// SPDX-License-Identifier: GPL-3.0-or-later
// Header declarations only: none of LibNTC's DLL import functions are referenced by name.
#pragma once
#include <initializer_list>
#include <libntc/ntc.h>

namespace abcent::stable {
enum class Code : uint32_t { Ok=0, WrongAbi=1, Unavailable=2, Input=3, Metadata=4, Weights=5, Shader=6 };
inline constexpr auto kWeight=ntc::InferenceWeightType::GenericInt8;
static_assert(ntc::InterfaceVersion==0x25121500);

struct Exports {
    decltype(&ntc::GetInterfaceVersion) interface_version;
    decltype(&ntc::GetLibraryVersion) library_version;
    decltype(&ntc::CreateContext) create;
    decltype(&ntc::DestroyContext) destroy;
};

class Context {
    const Exports& api;
    ntc::IContext* context=nullptr;
public:
    explicit Context(const Exports& exports) noexcept : api(exports) {}
    Context(const Context&)=delete;
    Context& operator=(const Context&)=delete;
    ~Context() noexcept { if (context) api.destroy(context); }
    ntc::IContext* get() const noexcept { return context; }
    Code open(void* owning_id3d12device) {
        if (!owning_id3d12device || context) return Code::Unavailable;
        if (!api.interface_version || !api.library_version || !api.create || !api.destroy
            || api.interface_version()!=ntc::InterfaceVersion) return Code::WrongAbi;
        const auto ver=api.library_version();
        if (ver.major!=0 || ver.minor!=10 || ver.point!=1) return Code::WrongAbi;
        ntc::ContextParameters params{};
        params.graphicsApi=ntc::GraphicsAPI::D3D12;
        params.d3d12Device=owning_id3d12device;
        params.cudaDevice=ntc::DisableCudaDevice;
        params.enableCooperativeVector=false;
        const auto result=api.create(&context,params);
        return context && (result==ntc::Status::Ok || result==ntc::Status::CudaUnavailable)
            ? Code::Ok : Code::Unavailable;
    }
};

struct Shape { uint32_t width,height,mips,mip,slot; };
struct PassView {
    // Persistent static array inside reviewed LibNTC. Caller copies before ending the held module lease.
    const void* dxil;
    uint32_t bytes, constant_bytes, groups_x, groups_y;
    uint8_t constants[ntc::MaxComputePassConstantSize];
};
struct Piece {
    uint32_t kind, index, width, height, row, layers, mips, reserved;
    const void* data;
    size_t size;
};
using Receive = uint32_t (*)(void*, const Piece*);
static_assert(sizeof(Piece)==48);
static_assert(sizeof(Exports)==32 && sizeof(Shape)==20 && sizeof(PassView)==712);
}
