// SPDX-License-Identifier: GPL-3.0-or-later
//! Explicit private stable620 lab entrypoint. Does not read title/profile/save/cache paths.
use std::{ffi::{CStr,OsString,c_void},num::NonZeroU64,os::windows::ffi::OsStringExt,
          path::{Path,PathBuf},ptr::{NonNull,null_mut}};
use windows::core::Interface;
use windows_sys::Win32::{
    Foundation::{FreeLibrary,HMODULE},
    System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,GetModuleFileNameW,GetModuleHandleExW,
        GetProcAddress,LOAD_LIBRARY_SEARCH_SYSTEM32,LoadLibraryExW,SetDefaultDllDirectories},
    System::ProcessStatus::{EnumProcessModulesEx,LIST_MODULES_64BIT},
    System::Threading::GetCurrentProcess,
};
use crate::dlss::nr::same_location;
use super::{Hold,Host,Pass,ReviewedRuntime,Shape,check_host,facts,identity,
    engineering::{Denial,ReviewedEngineeringBundle,open_stable620_engineering_host},
    engineering_policy::BundlePin,
    lab_policy::{CORE_BYTES,CORE_SHA,HEIGHT,LabMode,ORIGINAL_BYTES,
                 Pins,VENDOR_BYTES,VENDOR_SHA,WIDTH},
    lab_scope::{CORE,LIB,Pinned,Scope,wide},
};
#[derive(Clone,Copy,Debug)] pub(super) struct Stop(pub(super) &'static str);

struct Module(HMODULE);
impl Drop for Module {fn drop(&mut self){unsafe{FreeLibrary(self.0)};}}
impl Module{
    fn grab(flags:u32,key:*const u16)->Result<Self,Stop>{
        let mut h=null_mut();
        // SAFETY: key is either a valid wide module name or a live address in its mapped image.
        if unsafe{GetModuleHandleExW(flags,key,&mut h)}==0 || h.is_null(){
            return Err(Stop("module-address"));
        }
        Ok(Self(h))
    }
    fn named(name:&str)->Result<Self,Stop>{
        let w=wide(std::ffi::OsStr::new(name))?;
        Self::grab(0,w.as_ptr())
    }
    fn owner(address:*const c_void)->Result<Self,Stop>{
        if address.is_null(){return Err(Stop("module-address"));}
        Self::grab(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,address.cast())
    }
    fn stage(p:&Pinned)->Result<Self,Stop>{
        p.at(&p.path)?;
        let w=wide(p.path.as_os_str())?;
        // SAFETY: held expected official wholesale DLL. Deny cwd/PATH
        // or app-local dependency search even for use inside its module.
        let h=unsafe{LoadLibraryExW(w.as_ptr(),null_mut(),LOAD_LIBRARY_SEARCH_SYSTEM32)};
        if h.is_null(){return Err(Stop("libntc-load"));}
        let h=Self(h); h.recheck(p)?; Ok(h)
    }
    fn recheck(&self,p:&Pinned)->Result<(),Stop>{p.at(&module_path(self.0)?)}
    fn checked_export(&self,n:&CStr)->Result<NonNull<c_void>,Stop>{
        // SAFETY: reference held for the exact module, native null-terminated export names.
        let f=unsafe{GetProcAddress(self.0,n.as_ptr().cast())}.ok_or(Stop("libntc-missing-export"))?;
        let p=NonNull::new(f as *mut c_void).ok_or(Stop("libntc-missing-export"))?;
        if Self::owner(p.as_ptr())?.0!=self.0 {return Err(Stop("libntc-forwarded-export"));}
        Ok(p)
    }
    fn exports(&self)->Result<[NonNull<c_void>;4],Stop>{
        Ok([self.checked_export(c"GetInterfaceVersion")?,self.checked_export(c"GetLibraryVersion")?,
            self.checked_export(c"CreateContext")?,self.checked_export(c"DestroyContext")?])
    }
}
fn module_path(h:HMODULE)->Result<PathBuf,Stop>{
    if h.is_null(){return Err(Stop("module-null"));}
    let mut name=vec![0u16;32768];
    // SAFETY: live handle and a writable UTF-16 buffer.
    let len=unsafe{GetModuleFileNameW(h,name.as_mut_ptr(),name.len() as u32)} as usize;
    if len==0 || len>=name.len(){return Err(Stop("module-path"));}
    Ok(OsString::from_wide(&name[..len]).into())
}
#[link(name="kernel32")]
unsafe extern "system" {fn GetSystemWindowsDirectoryW(dir:*mut u16,size:u32)->u32;}
fn system_root()->Result<PathBuf,Stop>{
    let mut name=vec![0u16;32768];
    // SAFETY: OS routine needs exactly this writable UTF16 buffer; never consult process env.
    let len=unsafe{GetSystemWindowsDirectoryW(name.as_mut_ptr(),name.len() as u32)} as usize;
    if len==0 || len>=name.len(){return Err(Stop("system-root"));}
    Ok(OsString::from_wide(&name[..len]).into())
}
fn nested(path:&Path,dir:&Path)->bool{
    let Some(parent)=path.parent() else { return false; };
    parent.ancestors().any(|a|same_location(dir,a))
}
struct Loaded { core:Module,lib:Module,exe:PathBuf,system:PathBuf,winsxs:PathBuf }
impl Loaded{
    fn recheck(&self,scope:&Scope,core:&Pinned,vendor:&Pinned,host:&Host)->Result<(),Stop>{
        scope.check_dirs()?;
        self.core.recheck(core)?; self.lib.recheck(vendor)?;
        // Bind the live device, not merely a correct DLL also mapped in this process.
        let method=host.device.vtable().GetAdapterLuid as *const c_void;
        if Module::owner(method)?.0!=self.core.0 {return Err(Stop("device-is-not-pinned-core"));}
        let mut h=[null_mut();512];
        let size=std::mem::size_of_val(&h) as u32;
        let mut filled=0;
        // SAFETY: Windows fills this own-process array of native module handles.
        if unsafe{EnumProcessModulesEx(GetCurrentProcess(),h.as_mut_ptr(),size,&mut filled,LIST_MODULES_64BIT)}==0
           || filled>size || filled%size_of::<HMODULE>() as u32!=0 {
            return Err(Stop("module-list"));
        }
        let count=filled as usize/size_of::<HMODULE>();
        if count==0 || !h[..count].contains(&self.core.0) || !h[..count].contains(&self.lib.0) {
            return Err(Stop("module-list-drift"));
        }
        for &m in &h[..count]{
            let p=module_path(m)?;
            if p.file_name().is_some_and(|s|s.eq_ignore_ascii_case("d3d12SDKLayers.dll")){
                return Err(Stop("debug-layer-unexpected"));
            }
            if m!=self.core.0 && m!=self.lib.0 && !same_location(&self.exe,&p)
                && !nested(&p,&self.system) && !nested(&p,&self.winsxs) {
                return Err(Stop("unreviewed-loaded-module"));
            }
        }
        Ok(())
    }
}

unsafe extern "C" {
    fn abcent_ntc620_describe(device:*mut c_void,exports:*const super::Exports,shape:*const Shape,
        bytes:*const u8,size:usize,pass:*mut Pass)->u32;
    #[cfg(feature = "v8-ntc-lf1024-engineering")]
    fn abcent_ntc620_lf1024_describe(device:*mut c_void,exports:*const super::Exports,shape:*const Shape,
        bytes:*const u8,size:usize,pass:*mut Pass)->u32;
    #[cfg(feature = "v8-ntc-lf1024-engineering")]
    fn abcent_ntc620_bc4_pass(device:*mut c_void,exports:*const super::Exports,
        width:u32,height:u32,pass:*mut Pass)->u32;
}
fn context_failure(status:u32)->Stop{
    Stop(match status{1=>"libntc-abi",2=>"stable-context-unavailable",3|4=>"metadata",5=>"generic-int8-weights",
        _=>"stable-dxil-description"})
}
type GenericDescribe = unsafe extern "C" fn(*mut c_void, *const super::Exports, *const Shape,
    *const u8, usize, *mut Pass) -> u32;
#[derive(Clone, Copy)]
struct Described {
    hash: [u8;32],
    bytes: u32,
}
fn empty_pass() -> Pass {
    Pass { dxil: std::ptr::null(), bytes: 0, constant_bytes: 0, groups_x: 0, groups_y: 0,
        constants: [0; super::CONSTANT_BYTES] }
}
fn reviewed_packet(host: &Host, rt: &ReviewedRuntime<'_>, generation: NonZeroU64, pass: &Pass,
    groups_x: u32, groups_y: u32) -> Result<Described,Stop> {
    if !super::dispatch::alive(host) || identity(host,generation).map_err(native)?!=rt.bound {
        return Err(Stop("describe-device-removed"));
    }
    if pass.dxil.is_null() || !(4..=super::MAX_SHADER).contains(&(pass.bytes as usize))
        || pass.constant_bytes==0 || pass.constant_bytes as usize>super::CONSTANT_BYTES
        || !(1..=groups_x).contains(&pass.groups_x) || !(1..=groups_y).contains(&pass.groups_y) {
        return Err(Stop("describe-pass-shape"));
    }
    // SAFETY: context returned static bytes from the still-held reviewed module.
    let data=unsafe{std::slice::from_raw_parts(pass.dxil,pass.bytes as usize)};
    if !data.starts_with(b"DXBC"){return Err(Stop("describe-dxbc-header"));}
    Ok(Described { hash: *blake3::hash(data).as_bytes(), bytes: pass.bytes })
}
fn describe(host:&Host,rt:&ReviewedRuntime<'_>,generation:NonZeroU64,ntex:&[u8],
    shape: &Shape, boundary: GenericDescribe) -> Result<Described,Stop>{
    check_host(620,true,rt.bound,facts(host,generation).map_err(native)?).map_err(|g|native(g.into()))?;
    let mut pass = empty_pass();
    // SAFETY: owner-matched verified runtime/export lease, exact immutable owned NTEX,
    // a matching packet size and writable output. No resource/queue submission.
    let result=unsafe{boundary(host.device.as_raw(),&rt.exports,shape,ntex.as_ptr(),ntex.len(),&mut pass)};
    if result!=0 {return Err(context_failure(result));}
    reviewed_packet(host,rt,generation,&pass,65535,65535)
}
#[cfg(feature = "v8-ntc-lf1024-engineering")]
fn describe_bc4_lf1024(host: &Host, rt: &ReviewedRuntime<'_>, generation: NonZeroU64) -> Result<Described,Stop> {
    use super::lf1024_policy::{WIDTH, HEIGHT};
    check_host(620,true,rt.bound,facts(host,generation).map_err(native)?).map_err(|g|native(g.into()))?;
    let mut pass = empty_pass();
    // SAFETY: same held owner and official BC4 shader descriptor, no GPU submission.
    let result=unsafe { abcent_ntc620_bc4_pass(host.device.as_raw(), &rt.exports, WIDTH, HEIGHT, &mut pass) };
    if result != 0 { return Err(Stop("lf1024-stable-bc4-describe")); }
    reviewed_packet(host,rt,generation,&pass,WIDTH/4,HEIGHT/4)
}
fn native(e:Hold)->Stop{
    Stop(match e{Hold::LoadedCore=>"stable-core",Hold::OwnerChanged=>"device-owner",
        Hold::DeviceRemoved=>"device-removed",Hold::Unsupported=>"stable-dp4a-unsupported",
        Hold::NoOriginal=>"original-not-witnessed",Hold::Material=>"material",Hold::Abi=>"libntc-abi",
        Hold::ProviderUnavailable=>"stable-context-unavailable",Hold::NoInt8Weights=>"generic-int8-weights",
        Hold::Shader=>"stable-dxil-pin"})
}
fn denied(e:Denial)->Stop{
    Stop(match e{
        Denial::Bundle(_)=>"asset-spec",Denial::Pin=>"asset-pin",Denial::AlreadyUsed=>"one-shot-consumed",
        Denial::OffTitle=>"not-isolated-host",Denial::Device=>"device-removed-or-owner",
        Denial::LayoutAt(_)=>"native-layout",Denial::OriginalMismatch=>"original-bc4-copy",
        #[cfg(feature = "v8-ntc-lf1024-engineering")]
        Denial::Budget=>"lf1024-co-resident-memory-budget",
        Denial::Timeout=>"gpu-fence-timeout",Denial::Uncertain=>"gpu-submit-uncertain",Denial::RuntimeReview=>"runtime-custody-drift",
        Denial::Native(e)=>return native(e),Denial::Stage(e)=>match e{
            super::dispatch::Stop::Busy=>"stable-queue-busy",
            super::dispatch::Stop::Host(e)=>return native(e),
            super::dispatch::Stop::Layout|super::dispatch::Stop::LayoutAt(_)=>"stable-resource-layout",
            super::dispatch::Stop::Api(_)=>"stable-d3d12-api",
            super::dispatch::Stop::ExecuteUncertain=>"stable-execute-signal-uncertain",
            super::dispatch::Stop::ReadbackMismatch=>"stable-readback-custody-or-sentinel",
            super::dispatch::Stop::Wait(e)=>match e {
                super::dispatch_proof::Wait::Pending=>"stable-fence-not-completed",
                super::dispatch_proof::Wait::RestartRequired=>"stable-restart-required",
                super::dispatch_proof::Wait::DeviceRemoved=>"stable-device-removed",
                super::dispatch_proof::Wait::Owner=>"stable-owner-generation-changed",
                super::dispatch_proof::Wait::Material=>"stable-material-drift",
                super::dispatch_proof::Wait::UntrustedFence=>"stable-untrusted-fence",
            },
        },
        Denial::Api(_)=>"native-d3d12-api",
    })
}
struct InputFiles { original: (u64, &'static str), ntex: (u64, &'static str),
    teacher:Option<(u64,&'static str)> }
fn with_held_runtime<R>(
    luid: u64,
    files: InputFiles,
    within_deadline:impl Fn()->bool,
    observe: impl FnOnce(&Host, &ReviewedRuntime<'_>, NonZeroU64, &[u8], &[u8],Option<&[u8]>,
        &dyn Fn() -> Result<(),Stop>) -> Result<R,Stop>,
) -> Result<R,Stop> {
    if std::env::vars_os().any(|(key,_)|{
        let key=key.to_ascii_uppercase();
        let k=key.as_encoded_bytes();
        [b"LARP_".as_slice(), b"VKD3D",b"D3D12_",b"DXGI_",b"SL_",b"NVSDK_",b"NVAPI_",b"NV_"]
            .iter().any(|prefix|k.starts_with(prefix))
    }) {return Err(Stop("unexpected-runtime-overrides"));}
    if !within_deadline(){return Err(Stop("lf1024-run-deadline"));}
    let scope=Scope::acquire(files.teacher.is_some())?;
    let core=Pinned::acquire(scope.core(),CORE_BYTES,CORE_SHA)?;
    let vendor=Pinned::acquire(scope.vendor(),VENDOR_BYTES,VENDOR_SHA)?;
    let mut ntex=Pinned::acquire(scope.ntex(),files.ntex.0,files.ntex.1)?;
    let mut original=Pinned::acquire(scope.original(),files.original.0,files.original.1)?;
    let ntex_bytes=ntex.read_input()?;
    let original_bytes=original.read_input()?;
    let mut teacher=files.teacher.map(|(n,h)|Pinned::acquire(scope.teacher(),n,h)).transpose()?;
    let teacher_bytes=teacher.as_mut().map(Pinned::read_input).transpose()?;
    if !within_deadline(){return Err(Stop("lf1024-run-deadline"));}
    // The existing Steamline signature verifier is cache-only when a
    // publisher is specified. We require both exact bytes and Microsoft Corp.
    crate::streamline::verify_signed_by(&core.path,"Microsoft Corporation").map_err(|_|Stop("core-signer"))?;
    core.at(&core.path)?;
    // SAFETY: explicit dedicated process, valid Windows loader flag. DLL search
    // must not be widened by inherited process environment or working directory.
    if unsafe{SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)}==0 {
        return Err(Stop("system32-only-policy"));
    }
    if Module::named(CORE).is_ok() {return Err(Stop("core-loaded-before-admission"));}
    if Module::named(LIB).is_ok() {return Err(Stop("libntc-loaded-before-admission"));}
    if !within_deadline(){return Err(Stop("lf1024-run-deadline"));}
    let host=open_stable620_engineering_host(luid).map_err(denied)?;
    let generation=NonZeroU64::MIN; // one freshly created dedicated Host, never recovers/reuses an epoch.
    let owner=identity(host,generation).map_err(native)?;
    if owner.luid!=luid { return Err(Stop("actual-host-adapter")); }
    let compiled=Module::named(CORE)?;
    compiled.recheck(&core)?;
    // Verify the exact native device implementation even before staging NVIDIA code.
    if Module::owner(host.device.vtable().GetAdapterLuid as *const c_void)?.0!=compiled.0{
        return Err(Stop("device-is-not-pinned-core"));
    }
    let lib=Module::stage(&vendor)?;
    let system=system_root()?;
    let loaded=Loaded{core:compiled,lib,system:system.join("System32"),winsxs:system.join("WinSxS"),
        exe:std::env::current_exe().map_err(|_|Stop("current-exe"))?};
    let still_reviewed=||{
        loaded.recheck(&scope,&core,&vendor,host)?;
        ntex.at(&ntex.path)?; original.at(&original.path)?;
        if let Some(t)=&teacher{t.at(&t.path)?;}
        if !within_deadline(){return Err(Stop("lf1024-run-deadline"));}
        Ok::<(),Stop>(())
    };
    still_reviewed()?;
    let exports=loaded.lib.exports()?;
    // SAFETY: both DLLs and owning capsule are held and verified; interface/semantic ABI
    // and GenericInt8 are additionally checked by the existing C++ boundary.
    let rt=unsafe{ReviewedRuntime::from_reviewed_loaded(&loaded,host,generation,620,exports)}.map_err(native)?;
    observe(host,&rt,generation,&original_bytes,&ntex_bytes,teacher_bytes.as_deref(),&still_reviewed)
}
fn runtime_run(mode:LabMode)->Result<(i32,String),Stop>{
    // Local synthetic roughness fixture, independent of the upstream reference.
    #[cfg(feature = "ntc-local-fixture")]
    let (original_sha, ntex_len, ntex_sha) = (
        "937DD024A16E907FDCE81D1FAFFB5B6781796CE32627FE9AF9F96F6198840AA3", 82144,
        "B6060E2EF5EA7EF3BA282F50A935CC7FD2A3A60818CE1C01E656C1A84B07BCFF");
    #[cfg(not(feature = "ntc-local-fixture"))]
    use super::lab_policy::{NTEX_BYTES,NTEX_SHA,ORIGINAL_SHA};
    #[cfg(not(feature = "ntc-local-fixture"))]
    let (original_sha, ntex_len, ntex_sha) = (ORIGINAL_SHA, NTEX_BYTES, NTEX_SHA);
    let pins=Pins::parse(mode,option_env!("ABCENT_STABLE620_LAB_LUID"),option_env!("ABCENT_STABLE620_LAB_DXIL"))
        .ok_or(Stop("not-reviewed-build-pins"))?;
    with_held_runtime(pins.luid, InputFiles{original:(ORIGINAL_BYTES,original_sha),ntex:(ntex_len,ntex_sha),teacher:None},
        ||true, |host, rt, generation, original_bytes, ntex_bytes, _teacher, still_reviewed| {
    let shape=Shape{width:WIDTH,height:HEIGHT,mips:1,mip:0,slot:0};
    let info=describe(host,rt,generation,ntex_bytes,&shape,abcent_ntc620_describe)?;
    let observed=blake3::Hash::from_bytes(info.hash);
    let dxil_bytes=info.bytes;
    still_reviewed()?;
    if mode==LabMode::Describe {
        return Ok((0,format!(concat!("{{\"scope\":\"stable620-off-title\",\"event\":\"generic-int8-described\",",
            "\"sdk_export\":620,\"dxil_blake3\":\"{}\",\"dxil_bytes\":{},\"gpu_dispatched\":false,",
            "\"game_allowed\":false,\"cache_v2_effective\":false}}"),observed,dxil_bytes)));
    }
    let pinned=pins.shader.ok_or(Stop("stable-dxil-pin"))?;
    if info.hash!=pinned {return Err(Stop("stable-dxil-pin"));}
    let pin=BundlePin{width:WIDTH,height:HEIGHT,source_len:ORIGINAL_BYTES as usize,ntex_len:ntex_len as usize,
        source:*blake3::hash(original_bytes).as_bytes(),ntex:*blake3::hash(ntex_bytes).as_bytes(),shader:pinned};
    // SAFETY: the two separate independently reviewed C1 lineage pins above
    // are immutable here; ORIGINAL is from authored roughness A, not any NTC
    // result. Prior Preview quality receipt is engineering-only. This run's
    // new and independently build-reviewed Stable DXIL still must match 0014.
    let assets=unsafe{ReviewedEngineeringBundle::after_verified_original_and_recipe(pin,original_bytes,ntex_bytes)}
        .map_err(denied)?;
    let r=host.compose_stable620_engineering_once(generation,rt,&assets,||still_reviewed().is_ok()).map_err(denied)?;
    still_reviewed()?;
    let strict=r.quality.strict(WIDTH*HEIGHT);
    let status=if strict {"strict-reference-comparison-pass"} else {"independent-quality-review-required"};
    Ok((if strict{0}else{79},format!(concat!("{{\"scope\":\"stable620-off-title\",\"event\":\"same-host-native-readback\",",
        "\"sdk_export\":{},\"dxil_blake3\":\"{}\",\"original_blake3\":\"{}\",\"ntex_blake3\":\"{}\",",
        "\"linear_blake3\":\"{}\",\"original_bc4_copy_exact\":true,\"quality\":\"{}\",",
        "\"linear_r_samples\":{},\"over_two_unorm8\":{},\"max_milli_unorm8\":{},\"mean_milli_unorm8\":{},",
        "\"gpu_dispatched\":true,\"game_allowed\":false,\"cache_v2_effective\":false}}"),
        r.sdk,observed,blake3::Hash::from_bytes(r.source_digest),blake3::Hash::from_bytes(r.ntex_digest),
        blake3::Hash::from_bytes(r.linear_readback),status,r.quality.samples,r.quality.above_two,
        r.quality.max_milli,r.quality.mean_milli().ok_or(Stop("no-linear-samples"))?)))
    })
}
/// Explicit early lab CLI, no default route, title launch, or external installation.
pub fn private_stable620_lab(mode:LabMode)->(i32,String){
    runtime_run(mode).unwrap_or_else(|e|(78,format!(
        "{{\"scope\":\"stable620-off-title\",\"event\":\"blocked\",\"reason\":\"{}\",\"game_allowed\":false,\"cache_v2_effective\":false}}",e.0)))
}

#[cfg(feature = "v8-ntc-lf1024-engineering")]
fn tail_runtime_run(mode:super::lf1024_policy::TailMode,
    failure:&mut Option<super::api_diagnostic::ApiReport>,
    layout:&mut Option<super::layout_diagnostic::LayoutIssue>,
    progress:&mut super::layout_diagnostic::Progress)->Result<(i32,String),Stop> {
    use super::{
        engineering::TailRecipe,
        dispatch::bc4_output::ReviewedBc4Kernel,
        lf1024_policy as profile,
        sampler::tail_record::ReviewedTailShader,
        lf1024_limits::{HardStop,RunBudget},
    };
    // Compile-bound pins only. No shell/CLI/file/environment can make a
    // Describe PE acquire Run authority. Reject BEFORE Scope or device.
    let p=profile::parse(mode,option_env!("ABCENT_STABLE620_LF1024_LUID"),
        option_env!("ABCENT_STABLE620_LF1024_GENERIC_DXIL"), option_env!("ABCENT_STABLE620_LF1024_BC4_DXIL"),
        option_env!("ABCENT_STABLE620_LF1024_TAIL_DXIL")).ok_or(Stop("lf1024-unreviewed-build-pins"))?;
    let clock=p.shaders.map(|_|HardStop::start()).transpose().map_err(|_|Stop("lf1024-watchdog-start"))?;
    let files=InputFiles{original:(profile::ORIGINAL_BYTES,profile::ORIGINAL_SHA),ntex:(profile::NTEX_BYTES,profile::NTEX_SHA),
        teacher:p.shaders.map(|_|(profile::TEACHER_BYTES,profile::TEACHER_SHA))};
    with_held_runtime(p.luid,files,||clock.as_ref().is_none_or(HardStop::within_global),
        |host,rt,generation,original,ntex,teacher,still_reviewed|{
        let shape=Shape{width:profile::WIDTH,height:profile::HEIGHT,mips:1,mip:0,slot:0};
        let generic=describe(host,rt,generation,ntex,&shape,abcent_ntc620_lf1024_describe)?;
        still_reviewed()?;
        let bc4=describe_bc4_lf1024(host,rt,generation)?;
        let tail=ReviewedTailShader::describe_digest().map_err(|_|Stop("lf1024-translated-tail-describe"))?;
        still_reviewed()?;
        let hex=blake3::Hash::from_bytes;
        let Some(pins)=p.shaders else {
            // Neither heap capacity allocation, resource upload, nor dispatch.
            return Ok((0,format!(concat!("{{\"scope\":\"stable620-lf1024-a-off-title\",",
                "\"event\":\"paired-tail-described\",\"width\":1024,\"height\":1024,\"mips\":1,",
                "\"generic_blake3\":\"{}\",\"generic_bytes\":{},\"bc4_blake3\":\"{}\",\"bc4_bytes\":{},",
                "\"tail_blake3\":\"{}\",\"gpu_dispatched\":false,\"game_allowed\":false,",
                "\"cache_v2_effective\":false}}"),hex(generic.hash),generic.bytes,hex(bc4.hash),bc4.bytes,hex(tail))));
        };
        // Any actual shader mismatch forbids even original upload / heap-cap probe.
        if (generic.hash,bc4.hash,tail)!=(pins.generic,pins.bc4,pins.tail) {
            return Err(Stop("lf1024-reviewed-shader-digest-mismatch"));
        }
        let clock=clock.as_ref().ok_or(Stop("lf1024-watchdog-absent"))?;
        let teacher=teacher.ok_or(Stop("lf1024-authored-r8-absent"))?;
        still_reviewed()?;
        let budget=RunBudget::enter(host,generation).map_err(|e|{
            if let super::dispatch::Stop::LayoutAt(site)=e.at("lab-budget") {*layout=Some(site);}
            Stop("lf1024-co-resident-memory-budget")
        })?;
        let pin=BundlePin{width:profile::WIDTH,height:profile::HEIGHT,source_len:profile::ORIGINAL_BYTES as usize,
            ntex_len:profile::NTEX_BYTES as usize,source:*blake3::hash(original).as_bytes(),
            ntex:*blake3::hash(ntex).as_bytes(),shader:pins.generic};
        // SAFETY: each file identity was independently hard-pinned by exact
        // SHA-256+size, the originals are authored independent BC4, the
        // three build shader pins came from separate Describe-only review.
        let assets=unsafe{ReviewedEngineeringBundle::after_verified_original_and_recipe(pin,original,ntex)}
            .map_err(denied)?;
        let kernel=unsafe{ReviewedBc4Kernel::after_audited_hash(pins.bc4)}
            .ok_or(Stop("lf1024-bc4-build-pin"))?;
        // This fixed-table engineering shader has no view-heap direct
        // indexing. Do not query, publish or allocate any ordinary view
        // capacity for it; the existing larger DXGI guard still covers it.
        still_reviewed()?;
        if !budget.current(host,generation){return Err(Stop("lf1024-co-resident-memory-budget"));}
        let shader=ReviewedTailShader::after_compiled_pin(pins.tail)
            .map_err(|_|Stop("lf1024-tail-digest-before-pair"))?;
        let (linear, pair)=host.compose_lf1024_a_once(generation,rt,&assets,
            ||still_reviewed().is_ok(),TailRecipe{bc4:&kernel,shader:&shader,clock,budget:&budget,teacher},progress)
            .map_err(|e|{*failure=e.api_report();*layout=e.layout_report();denied(e)})?;
        still_reviewed()?;
        if !budget.current(host,generation){return Err(Stop("lf1024-co-resident-memory-budget"));}
        let (envelope,charges)=budget.reporting().ok_or(Stop("lf1024-allocation-ledger"))?;
        let quality=linear.quality.strict(profile::WIDTH*profile::HEIGHT);
        let author=linear.authored_r8_quality.ok_or(Stop("lf1024-authored-r8-unmeasured"))?;
        let author_ok=author.strict(profile::WIDTH*profile::HEIGHT);
        let pass=quality && author_ok && pair.typed_bc4_quality && pair.point.within_two;
        Ok((if pass{0}else{79},format!(concat!("{{\"scope\":\"stable620-lf1024-a-off-title\",",
            "\"event\":\"same-host-paired-private-tail\",\"width\":1024,\"height\":1024,\"mips\":1,",
            "\"generic_blake3\":\"{}\",\"bc4_blake3\":\"{}\",\"tail_blake3\":\"{}\",",
            "\"native_bc4_blake3\":\"{}\",\"original_bc4_copy_exact\":true,\"linear_rgba_blake3\":\"{}\",",
            "\"linear_samples\":{},\"linear_over_two\":{},\"linear_strict\":{},\"bc4_strict\":{},",
            "\"point_original\":{},\"point_candidate\":{},\"point_independent\":{},\"point_within_two\":{},",
            "\"point_witness_blake3\":\"{}\",\"authored_r8_samples\":{},\"authored_r8_over_two\":{},",
            "\"authored_r8_max_milli\":{},\"authored_r8_strict\":{},\"guard_each_segment_bytes\":{},",
            "\"allocation_info_charged_default_bytes\":{},\"allocation_info_charged_upload_bytes\":{},",
            "\"allocation_info_charged_readback_bytes\":{},\"elapsed_ms\":{},",
            "\"gpu_dispatched\":true,\"game_allowed\":false,\"cache_v2_effective\":false}}"),
            hex(generic.hash),hex(bc4.hash),hex(tail),hex(pair.typed_bc4_hash),hex(linear.linear_readback),
            linear.quality.samples,linear.quality.above_two,quality,pair.typed_bc4_quality,
            pair.point.original,pair.point.candidate,pair.point.independent,pair.point.within_two,hex(pair.point.readback_hash),
            author.samples,author.above_two,author.max_milli,author_ok,envelope,charges[0],charges[1],charges[2],
            clock.elapsed_report())))
    })
}
#[cfg(feature = "v8-ntc-lf1024-engineering")]
pub fn private_stable620_tail_lab(mode: super::lf1024_policy::TailMode) -> (i32,String) {
    let mut failure=None;
    let mut layout=None;
    let mut progress=super::layout_diagnostic::Progress::default();
    tail_runtime_run(mode,&mut failure,&mut layout,&mut progress).unwrap_or_else(|e|{
        let api=failure.map_or_else(String::new,super::api_diagnostic::ApiReport::json_fields);
        let guard=layout.map_or_else(String::new,|l:super::layout_diagnostic::LayoutIssue|l.json_fields(progress));
        (78,format!(
            "{{\"scope\":\"stable620-lf1024-a-off-title\",\"event\":\"blocked\",\"reason\":\"{}\"{}{},\"game_allowed\":false,\"cache_v2_effective\":false}}",e.0,api,guard))
    })
}
