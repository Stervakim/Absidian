//! Compiles D3D12 Memory Allocator and the layer's two C functions over it (`d3d12ma/`), for
//! `src/texheap.rs`. Only a Windows target has D3D12.

#[path = "stable_ntc/build_gate.rs"]
mod ntc_build_gate;

fn compile_private_ntc620() {
    use std::{env, fs, path::PathBuf};
    // The isolated LF1024 translator changes the shader-cache ABI. Keep it
    // out of the default title and 512x256 Stable620 builds.
    if env::var_os("CARGO_FEATURE_V8_PRIVATE_NTC_IMPORT").is_some() {
        let import = "../larp-shader/src/emit/private_ntc_import.rs";
        println!("cargo:rerun-if-changed={import}");
        assert!(std::path::Path::new(import).is_file(),
            "LF1024 needs the isolated tools/v8-ntc-lab/lf1024-translator.patch in a lab copy");
    }
    const HEADERS: &str = "ABCENT_PRIVATE_LIBNTC_HEADERS";
    println!("cargo:rerun-if-changed=stable_ntc");
    println!("cargo:rerun-if-env-changed={HEADERS}");
    let target = |n| env::var(n).unwrap_or_default();
    if !ntc_build_gate::selected(
        env::var_os("CARGO_FEATURE_V8_NTC_STABLE_INT8").is_some(),
        &target("CARGO_CFG_TARGET_OS"), &target("CARGO_CFG_TARGET_ENV"),
        &target("CARGO_CFG_TARGET_ARCH"),
    ).expect("private native NTC build gate") { return; }
    let external = PathBuf::from(env::var_os(HEADERS).expect("NTC620 exact private headers not supplied"));
    let headers = ntc_build_gate::checked_headers(&external).expect("NTC620 private header pin gate");
    let temp = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo private output"))
        .join(format!("ntc620-checked-{}", std::process::id()));
    fs::create_dir(&temp).expect("fresh private NTC build directory");
    for (name, bytes) in headers {
        println!("cargo:rerun-if-changed={}", external.join(name).display());
        let target = temp.join(name);
        fs::create_dir_all(target.parent().expect("fixed destination")).expect("private headers folder");
        fs::write(target, bytes).expect("private header snapshot");
    }
    // Link only our shim. No LibNTC or D3D12 import libraries.
    let mut shim = cc::Build::new();
    if env::var_os("CARGO_FEATURE_V8_NTC_LF1024_ENGINEERING").is_some() {
        shim.define("ABCENT_STABLE620_LF1024", Some("1"));
    }
    shim.cpp(true).std("c++17").flag("/EHsc").define("NTC_STATIC", Some("1"))
        .include(temp).file("stable_ntc/context.cpp").compile("abcent_ntc620_bridge");
}

mod warm_sources;

fn main() {
    warm_sources::configure();
    println!("cargo:rerun-if-env-changed=VODKA_BUILD_ID");
    let id = std::env::var("VODKA_BUILD_ID").unwrap_or_default();
    assert!(id.len() <= 80 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "invalid build identity for the archive helper");
    println!("cargo:rustc-env=CAV2_HELPER_BUILD_ID={id}");
    compile_private_ntc620();
    println!("cargo:rerun-if-changed=d3d12ma");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        // Avoid MSVC 17.10+ constexpr std::mutex ABI break (0xc0000005 in MSVCP140.dll!_Mtx_lock
        // on machines with Visual C++ Redistributable < 14.40).
        .define("_DISABLE_CONSTEXPR_MUTEX_CONSTRUCTOR", None)
        .include("d3d12ma")
        .file("d3d12ma/D3D12MemAlloc.cpp")
        .file("d3d12ma/shim.cpp")
        .warnings(false);
    // The shim catches what its counts throw (`d3d12ma/shim.cpp`); without
    // `/EHsc` MSVC catches it but runs no destructor on the way, so a lock
    // taken by a guard stays taken. GCC and Clang unwind by default.
    // (LarpCity PR #5691.)
    if build.get_compiler().is_like_msvc() {
        build.flag("/EHsc");
    }
    build.compile("larp_d3d12ma");
    // Keep MSVC's SEH in plain C, separate from the C++ shim's /EHsc.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
        && std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64")
    {
        cc::Build::new().file("d3d12ma/seh_guard.c").compile("larp_seh_guard");
    }
    // MinGW needs libuuid.a for D3D12MA's IID_IUnknown (PR #356).
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        println!("cargo:rustc-link-lib=uuid");
    }
}
