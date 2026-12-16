// SPDX-License-Identifier: GPL-3.0-or-later
#include "context.hpp"
#include <cassert>

using namespace abcent::stable;
static ntc::ContextParameters seen{};
static unsigned made{}, destroyed{};
static ntc::Status result=ntc::Status::CudaUnavailable;
static bool make_nonnull=true;
static int token;
static auto expected_context() -> ntc::IContext* {
    // ABI tests never dereference a fake context; only exercise lifetime and setup.
    return reinterpret_cast<ntc::IContext*>(&token);
}
static auto create(ntc::IContext** out, ntc::ContextParameters const& params) -> ntc::Status {
    ++made;
    seen=params;
    *out=make_nonnull ? expected_context() : nullptr;
    return result;
}
static void destroy(ntc::IContext* ctx) {
    assert(ctx==expected_context());
    ++destroyed;
}
static uint32_t version() { return ntc::InterfaceVersion; }
static uint32_t foreign_version() { return 0; }
static ntc::VersionInfo library() { return {0,10,1,nullptr,nullptr}; }
static ntc::VersionInfo newer_library() { return {0,10,2,nullptr,nullptr}; }
int main() {
    static_assert(kWeight==ntc::InferenceWeightType::GenericInt8);
    static_assert(kWeight!=ntc::InferenceWeightType::CoopVecFP8);
    int game_device;
    const Exports exact{version,library,create,destroy};
    {
        Context ctx(exact);
        assert(ctx.open(&game_device)==Code::Ok);
        assert(ctx.get()==expected_context() && made==1 && destroyed==0);
        assert(seen.d3d12Device==&game_device && seen.graphicsApi==ntc::GraphicsAPI::D3D12);
        assert(!seen.enableCooperativeVector && seen.cudaDevice==ntc::DisableCudaDevice);
        assert(seen.interfaceVersion==ntc::InterfaceVersion && !seen.pAllocator);
        assert(ctx.open(&game_device)==Code::Unavailable && made==1);
    }
    assert(destroyed==1);
    for (const auto exports : {Exports{foreign_version,library,create,destroy},
                                Exports{version,newer_library,create,destroy},
                                Exports{version,library,create,nullptr}}) {
        Context ctx(exports);
        assert(ctx.open(&game_device)==Code::WrongAbi && made==1);
    }
    { Context ctx(exact); assert(ctx.open(nullptr)==Code::Unavailable && made==1); }
    result=ntc::Status::CudaError;
    { Context ctx(exact); assert(ctx.open(&game_device)==Code::Unavailable); }
    assert(made==2 && destroyed==2);
    make_nonnull=false;
    result=ntc::Status::Ok;
    { Context ctx(exact); assert(ctx.open(&game_device)==Code::Unavailable); }
    assert(made==3 && destroyed==2);
}
