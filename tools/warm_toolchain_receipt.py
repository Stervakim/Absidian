#!/usr/bin/env python3
"""Compute an offline recipe receipt for the reviewed, isolated Linux->MSVC builder only.
Run in the exact workspace and shell used by cargo immediately before the locked release build.
No owner data, cache reads or GitHub operations. Do not copy a receipt between builders.
Missing inputs, unknown Rust flags or non-hermetic toolchains => do not set the build variable:
the runtime uses the exact executable as the manifest identity instead.
"""
import hashlib, json, os, sys, subprocess
from pathlib import Path
if len(sys.argv)!=2: raise SystemExit("usage: warm_toolchain_receipt.py /path/to/isolated-builder")
r=Path(sys.argv[1]).resolve(); wd=Path.cwd().resolve()
env=os.environ
def need(test, why):
    if not test: raise SystemExit(why)
cargo=r/'toolchain/bin/cargo'
target='x86_64-pc-windows-msvc'
sdk=r/'cross/msvc-sdk'
prefixes=['crt/lib/x86_64','sdk/lib/ucrt/x86_64','sdk/lib/um/x86_64']
flag='-C target-cpu=x86-64-v3'+''.join(' -L native='+str(sdk/p) for p in prefixes)
need(env.get('CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS')==flag,'unknown target flags')
need(all(not env.get(k) for k in ['RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS','CARGO_BUILD_RUSTFLAGS','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER','RUSTC','CARGO_BUILD_RUSTC','CL','_CL_','LINK','_LINK_','LD_PRELOAD','CFLAGS','CXXFLAGS','LDFLAGS','RUSTC_BOOTSTRAP']),'unreviewed compiler override')
need(Path(env['CARGO_HOME']).resolve()==r/'cargo-home','wrong CARGO_HOME')
need(not any((d/f).exists() for d in [r/'cargo-home',*(p/'.cargo' for p in wd.parents)] for f in ['config','config.toml']),'unexpected parent/Cargo-home config')
need(Path(env['CXX_x86_64_pc_windows_msvc'])==r/'cross/bin/clang-cl' and env['CC_x86_64_pc_windows_msvc']==env['CXX_x86_64_pc_windows_msvc'],'unexpected native compiler')
need(Path(env['CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER'])==r/'cross/bin/lld-link','unexpected native linker')
argv=[str(cargo),'tree','--offline','--locked','-p','larp','--target',target,'--features','abcent-private-playtest,ntc-onload,v8-texture-cache-v2-bcn','--format','{p} [{f}]','--prefix','none']
dep=subprocess.run(argv,stdout=subprocess.PIPE,check=True).stdout.replace(str(wd).encode(),b'<workspace>')
h=hashlib.sha256()
def field(x):
    h.update(len(x).to_bytes(8,'little'));h.update(x)
def digest(p):
    with p.open('rb') as f: return hashlib.file_digest(f,'sha256').digest()
roots=[r/'toolchain',r/'cross/bin',r/'cross/llvm',sdk,r/'cargo-home/registry/src']
field(b'absidian/msvc-reviewed-builder/v1');field(dep);field(digest(Path(__file__)))
for k,v in sorted(env.items()):
    if k.startswith(('CFLAGS','CXXFLAGS','CC_','CXX_','AR_','CARGO_PROFILE_','CARGO_TARGET_')) or k in ['INCLUDE','LIB','LD_LIBRARY_PATH']:
        field(k.encode());field(v.encode())
for folder in roots:
    need(folder.is_dir(),'missing builder input')
    for p in sorted(folder.rglob('*')):
        if p.is_symlink():
            field(str(p.relative_to(r)).encode());field(b'link');field(os.readlink(p).encode());continue
        if not p.is_file(): continue
        field(str(p.relative_to(r)).encode());field(digest(p))
# The pre-provisioned target stdlib can itself be a link outside the compiler directory.
# Hash contents under a logical target label, not just its link or the absolute location.
std=(r/'toolchain/lib/rustlib'/target).resolve(strict=True)
need((std/'lib').is_dir(), 'missing actual Windows stdlib')
for p in sorted(std.rglob('*')):
    if p.is_file():
        field(b'target-stdlib');field(str(p.relative_to(std)).encode());field(digest(p))
# ldd is used only for the local builder's known official compiler tools.
# In this environment clang loads a system libLLVM, not a file under the LLVM extraction.
deps=set()
for tool in [cargo,r/'toolchain/bin/rustc',r/'cross/bin/clang-cl',r/'cross/bin/lld-link',r/'cross/bin/llvm-lib',r/'cross/llvm/usr/lib/llvm-19/bin/llvm-ml']:
    lines=subprocess.check_output(['ldd',str(tool.resolve(strict=True))],text=True).splitlines()
    for line in lines:
        words=line.split()
        if not words or words[0].startswith('linux-vdso'): continue
        path=words[2] if len(words)>2 and words[1]=='=>' else words[0]
        need(path.startswith('/') and Path(path).is_file(),'unresolved builder library')
        deps.add(Path(path).resolve())
for p in sorted(deps):
    field(b'loaded-compiler-library');field(p.name.encode());field(digest(p))
print(h.hexdigest())
