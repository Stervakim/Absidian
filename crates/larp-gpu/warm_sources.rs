//! Conservative warm-manifest build identity (not a texture/shader ABI).
//! Inputs are framed and names are relative to the source root, never the build directory.
use std::{fs, io, path::Path};
fn field(h:&mut blake3::Hasher, b:&[u8]) { h.update(&(b.len() as u64).to_le_bytes()); h.update(b); }
pub fn inputs(h:&mut blake3::Hasher, root:&Path, names:&[&str])->io::Result<()> {
    fn walk(h:&mut blake3::Hasher, root:&Path, p:&Path)->io::Result<()> {
        let attr=fs::symlink_metadata(p)?;
        let name=p.strip_prefix(root).unwrap().to_str().ok_or_else(||io::Error::other("non-UTF8 input"))?.replace('\\',"/");
        field(h,name.as_bytes());
        if attr.is_dir() {
            field(h,b"dir");
            let mut children=fs::read_dir(p)?.map(|e|e.map(|e|e.path())).collect::<io::Result<Vec<_>>>()?;
            children.sort(); for c in children { walk(h,root,&c)?; }
        } else if attr.is_file() { field(h,b"file"); field(h,blake3::hash(&fs::read(p)?).as_bytes()); }
        else { return Err(io::Error::other("non-regular build input")); }
        Ok(())
    }
    for name in names { walk(h,root,&root.join(name))?; } Ok(())
}
/// Unknown recipes get the exact executable as their identity. A pinned checkout built twice with
/// the public release recipe may differ in its packaged build stamp without differing in its PSOs.
pub fn configure() {
    use std::{env,process::Command};
    const INPUTS:&[&str]=&["Cargo.toml","Cargo.lock","rust-toolchain.toml",".cargo","apps","crates","shaders","third-party"];
    let root=Path::new("../..");
    for name in INPUTS { println!("cargo:rerun-if-changed=../../{name}"); }
    for var in ["RUSTC","RUSTC_WRAPPER","RUSTC_WORKSPACE_WRAPPER","CARGO_ENCODED_RUSTFLAGS","TARGET","PROFILE","OPT_LEVEL","DEBUG","ABSIDIAN_PSO_BUILD_RECEIPT"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let key=(|| -> Option<String> {
        // Only the audited public build recipe; engineering SDK or unknown features/overrides
        // may add external input bytes. They retain the strict executable-scoped path.
        let mut features:Vec<_>=env::vars_os().filter_map(|(k,_)|k.to_str()?.strip_prefix("CARGO_FEATURE_").map(str::to_owned)).collect();
        features.sort();
        if features!=["ABCENT_PRIVATE_PLAYTEST","NTC_ONLOAD","V8_TEXTURE_CACHE_V2_BCN","V8_TEXTURE_ROUTE_SEAM"] {return None;}
        if env::var("TARGET").ok()?.as_str()!="x86_64-pc-windows-msvc" || env::var("PROFILE").ok()?.as_str()!="release" || env::var("OPT_LEVEL").ok()?.as_str()!="3" {return None;}
        if ["RUSTC_WRAPPER","RUSTC_WORKSPACE_WRAPPER"].iter().any(|k|env::var_os(k).is_some_and(|x|!x.is_empty())) {return None;}
        let receipt=env::var("ABSIDIAN_PSO_BUILD_RECEIPT").ok()?;
        let stamp=blake3::Hash::from_hex(receipt).ok()?;
        let flags=env::var("CARGO_ENCODED_RUSTFLAGS").ok()?;
        if !released_flags(&flags) {return None;}
        let v=Command::new(env::var_os("RUSTC")?).arg("-vV").output().ok()?;
        if !v.status.success() || !String::from_utf8_lossy(&v.stdout).lines().any(|s|s=="release: 1.98.1") {return None;}
        let mut h=blake3::Hasher::new(); field(&mut h,b"absidian/pipeline-recipe/v1");
        field(&mut h,&v.stdout);field(&mut h,stamp.as_bytes());
        let mut vars=env::vars_os().filter_map(|(k,v)| {let k=k.to_str()?; (k.starts_with("CARGO_CFG_")||k.starts_with("CARGO_FEATURE_")||k.starts_with("CARGO_PROFILE_")||matches!(k,"TARGET"|"PROFILE"|"DEBUG"|"OPT_LEVEL"|"CARGO_ENCODED_RUSTFLAGS")).then(||(k.to_owned(),v)) }).collect::<Vec<_>>();
        vars.sort_by(|a,b|a.0.cmp(&b.0));
        for(k,v)in vars {println!("cargo:rerun-if-env-changed={k}");field(&mut h,k.as_bytes());field(&mut h,v.to_str()?.as_bytes());}
        inputs(&mut h,root,INPUTS).ok()?;Some(h.finalize().to_hex().to_string())
    })().unwrap_or_default();
    println!("cargo:rustc-env=ABSIDIAN_PIPELINE_RECIPE={key}");
}

/// Additional native library search paths must be covered by the independently produced
/// build receipt. Refuse all other command-line changes, including custom cfg/link args.
pub fn released_flags(flags:&str)->bool {
    let v:Vec<_>=flags.split('\u{1f}').collect();
    let rest = match v.as_slice() {
        ["-C","target-cpu=x86-64-v3",xs @ ..] | ["-Ctarget-cpu=x86-64-v3",xs @ ..]=>xs,
        _=>return false,
    };
    let mut chunks=rest.chunks_exact(2);
    chunks.by_ref().all(|p|p[0]=="-L" && p[1].strip_prefix("native=").is_some_and(|p|!p.is_empty()))&& chunks.remainder().is_empty()
}
