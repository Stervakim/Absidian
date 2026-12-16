// SPDX-License-Identifier: GPL-3.0-or-later
//! Offline private sidecar producer and immutable lookup, not an NTC decoder.
//! No path discovery, SDK loading, game I/O, cache or renderer publication.
#![forbid(unsafe_code)]
#[path="../../../crates/larp-gpu/src/mip_source_view.rs"]
mod mip_source_view;
use larp_formats::texture::{Desc, Dimension, Layout, Swizzle};
use mip_source_view::{Finding, Link, capture};
use sha2::{Digest,Sha256};
mod index;
use index::*;
use std::fs::{File,OpenOptions};
use std::io::{self, Read, Write};
use std::process::ExitCode;

const BC4_BYTES: usize = 65536;
const BC4_SHA: &str = "c18b9a21ba3438737b3eaaad0b69f22226cc0c1e7f52a18d3f92114d8967a5f9";
const BC4_B_SHA: &str = "b02b7f34072a36d021134d1d983030eb021208173b9a45c80e8637ca40e9c9e8";
const NTEX_BYTES: usize = 248252;
const NTEX_SHA: &str = "9977f56eaa52c194444fd88bf197854d53ea4ba85ccaa4b16b768c3598430a0e";
const SRV: [u32;10] = [80,4,5768,0,0,1,0,0,0,0];
const C1: Binding = Binding { material: "abcent-roughness-c1-4096-v1/A", role: LINEAR_ROUGHNESS };
const CORNER_B: Binding = Binding { material: "abcent-roughness-c1-4096-v1/B", ..C1 };
const C1_POLICY: Profile = Profile { original: BC4_BYTES, encoded: NTEX_BYTES };
const PROFILE: &str = concat!(
    r#"{"id":"private-c1-a-diagnostic","decode":"CoopVecFP8-Preview722","source":"RGBA32F.R","target":"BC4_UNORM","#,
    r#""name":"roughness|ntcsem:Roughness:0:1","internalSlots":2,"texture":0,"first":0,"channels":1,"mip":0,"transfer":"Linear","storage":"UNORM8","#,
    r#""rtxntc":"8311b54b4ae6ff54e488799f18ffd12b40e7742d","libntc":"a8dca629c51708273560c08e9df771a496e49011","#,
    r#""headersSHA256":"1ab2ce0441090d35b0497641612435fc39a8c8e39be30fc5bfebde5763858d2a","#,
    r#""libraryBytes":6988800,"librarySHA256":"52ffc8a52966f2ddac32aae8facc6d70aa06852524c588b93275c84acc81189e"}"#,
);

fn sha(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }
struct Profile { original: usize, encoded: usize }
impl Profile {
    fn eligibility(&self) -> Reason {
        if self.encoded >= self.original { Reason::PayloadLargerThanBcn }
        else { Reason::AwaitingGpuProof } // a smaller blob is NOT an admission
    }
}

/// Tool-only owner: the caller keeps the original bytes. Use the actual LARP
/// source binding code, not a second version of its swizzle or hash algorithm.
struct Owned<'a> {
    original: &'a [u8],
    link: Link,
    binding: Option<Binding>,
}
impl Original for Owned<'_> {
    fn observed_link(&self) -> &Link { &self.link }
    fn authored_binding(&self) -> Option<Binding> { self.binding }
}
impl<'a> Owned<'a> {
    fn from_bc4(original: &'a [u8], mode: Swizzle, srv: [u32;10], binding: Option<Binding>)
        -> Result<Self,Reason>
    {
        if original.len()!=BC4_BYTES { return Err(Reason::SourceRejected); }
        let layout = Layout::new(&Desc {
            dimension: Dimension::Tex2d, width:512, height:256, depth:1,
            mips:1, element_bytes:8, block:4, samples:1, swizzle:mode,
        }).map_err(|_|Reason::SourceRejected)?;
        let mut memory = vec![0;layout.size as usize];
        layout.tile(&mut memory,0,0,original,1024,BC4_BYTES).map_err(|_|Reason::SourceRejected)?;
        let link = Link::default();
        let source = capture(&layout,&memory,80).map_err(|_|Reason::SourceRejected)?;
        if link.source(source)!=Finding::Waiting || link.view(80,srv)!=Finding::Joined {
            return Err(Reason::Unresolved);
        }
        Ok(Self{original,link,binding})
    }
}

// This is an EXPECTED descriptor, not a receipt. It cannot certify asset
// existence, decoding, quality, custody or authority to publish. The private
// control source and selected profile are pinned outside the sidecar.
struct Request<'a> { source: Owned<'a>, key: Key }
impl<'a> Request<'a> {
    fn owned_a(original: &'a [u8]) -> Result<Self,Reason> {
        if original.len()!=BC4_BYTES || sha(original)!=BC4_SHA { return Err(Reason::SourceRejected); }
        let source = Owned::from_bc4(original,Swizzle::LINEAR,SRV,Some(C1))?;
        let key = key(&source)?;
        Ok(Self{source,key})
    }
    fn manifest(&self) -> Vec<u8> {
        // Versioned canonical bytes, only static profile fields or computed
        // hashes. Never parse sidecar-provided paths, booleans or SDK pins.
        let key = blake3::Hash::from(self.key).to_hex();
        let profile_sha = sha(PROFILE.as_bytes());
        format!(concat!(
            "{{\"schema\":\"abcent.expected-immutable-material.v1\",\"material\":\"{}\",\"role\":\"{}\",",
            "\"rowsSHA256\":\"{}\",\"bytes\":{},\"resource\":80,\"width\":512,\"height\":256,\"mips\":1,",
            "\"typedSRV\":[80,4,5768,0,0,1,0,0,0,0],\"boundKeyBLAKE3\":\"{}\",",
            "\"profile\":{},\"profileSHA256\":\"{}\",\"expectedNTEXBytes\":{},",
            "\"expectedNTEXSHA256\":\"{}\",\"qualified\":false,\"publication\":false}}\n"
        ),C1.material,C1.role,BC4_SHA,BC4_BYTES,key,PROFILE,profile_sha,NTEX_BYTES,NTEX_SHA).into_bytes()
    }
}

/// Exactly one read snapshot (loop for short reads), at most n+1 bytes from
/// the already opened source. Do not retain or reopen a path after hashing.
fn exact(input: &mut dyn Read, n: usize) -> Result<Vec<u8>,Reason> {
    let bound = n.checked_add(1).ok_or(Reason::AssetLength)?;
    let mut bytes=Vec::new();
    bytes.try_reserve_exact(bound).map_err(|_|Reason::AssetRead)?;
    let mut src=input.take(bound as u64);
    src.read_to_end(&mut bytes).map_err(|_| Reason::AssetRead)?;
    if bytes.len()!=n { return Err(Reason::AssetLength); }
    Ok(bytes)
}

impl Catalog {
    /// Cold registration. Opening the asset is lazy: an untrusted sidecar or
    /// duplicate must not cause any NTEX I/O. Invalidity is local to this key.
    fn attach<R:Read>(&mut self, req: &Request<'_>, manifest: &[u8],
        open_asset: impl FnOnce()->Result<Option<R>,Reason>)
    {
        let check = || -> Result<Reason,Reason> {
            if key(&req.source)!=Ok(req.key) { return Err(Reason::Unresolved); }
            if manifest!=req.manifest() { return Err(Reason::ManifestRejected); }
            let mut reader=open_asset()?.ok_or(Reason::MissingAsset)?;
            let held=exact(&mut reader,NTEX_BYTES)?;
            if sha(&held)!=NTEX_SHA { return Err(Reason::AssetHash); }
            // Exact previously pinned blob. Its documented density already
            // fails. Drop the diagnostic snapshot here, do not forward bytes.
            Ok(C1_POLICY.eligibility())
        };
        self.register(req.key, ||check().unwrap_or_else(|reason|reason));
    }

    // The verified original and manifest are independent from the asset.
    // Missing descriptor, unreadable descriptor and rejected contents must
    // be distinguishable. Never turn a descriptor error into NoManifest.
    fn attach_files(&mut self, req: &Request<'_>) {
        let bytes = match opened("manifest.json").and_then(|f| f.map(|mut file|
            exact(&mut file,req.manifest().len())).transpose())
        {
            Ok(None) => return,
            Ok(Some(bytes)) => bytes,
            Err(why) => {
                let reason = if why==Reason::AssetLength {
                    Reason::ManifestRejected
                } else { Reason::ManifestRead };
                self.register(req.key, ||reason);
                return;
            }
        };
        self.attach(req,&bytes,||opened("material.ntc"));
    }

    #[cfg(test)]
    fn mount(&mut self, req:&Request<'_>, manifest:&[u8], input:Option<&mut dyn Read>) {
        self.attach(req,manifest,||Ok(input))
    }

}

// Private command line uses fixed local names inside a caller-owned working
// directory only. No path from a JSON field, env setting or game installation.
// No following the last symlink, including after a metadata/open race.
fn opened(name: &'static str) -> Result<Option<File>, Reason> {
    let info=match std::fs::symlink_metadata(name) {
        Ok(info)=>info, Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(None),
        Err(_)=>return Err(Reason::AssetRead),
    };
    if !regular(&info) { return Err(Reason::AssetRead); }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os="linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1).custom_flags(0x0020_0000); // READ only, OPEN_REPARSE_POINT
    }
    #[cfg(not(any(windows,target_os="linux")))]
    compile_error!("review private snapshot open policy for this platform");
    let file=options.open(name).map_err(|_|Reason::AssetRead)?;
    if !regular(&file.metadata().map_err(|_|Reason::AssetRead)?) { return Err(Reason::AssetRead); }
    Ok(Some(file))
}
fn regular(m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes()&0x400!=0 { return false; }
    }
    m.is_file()
}

fn run() -> Result<ExitCode,Reason> {
    let mut args=std::env::args_os().skip(1);
    let command=args.next();
    let action=command.as_ref().and_then(|s|s.to_str());
    if !matches!(action,Some("request"|"inspect")) || args.next().is_some() {
        eprintln!("Usage: abcent-owned-assets request|inspect (private control directory only)");
        return Ok(ExitCode::from(64));
    }
    let mut f=opened("original.bc4")?.ok_or(Reason::SourceRejected)?;
    let raw=exact(&mut f,BC4_BYTES).map_err(|_|Reason::SourceRejected)?;
    if action==Some("request") {
        let request=Request::owned_a(&raw)?;
        let mut out=io::stdout().lock();
        out.write_all(&request.manifest()).and_then(|_|out.flush()).map_err(|_|Reason::AssetRead)?;
        return Ok(ExitCode::SUCCESS);
    }
    let mut catalog=Catalog::default();
    // Build the expected descriptor from a LINEAR placement; perform the
    // look-up on a *separate* SW_64KB_S owner. B is another genuine reference
    // with no attached asset; never treat an A sidecar as a B candidate.
    let (binding,corner)=match sha(&raw).as_str() {
        BC4_SHA => {
            catalog.attach_files(&Request::owned_a(&raw)?);
            (C1,"A")
        }
        BC4_B_SHA => (CORNER_B,"B"),
        _=>return Err(Reason::SourceRejected),
    };
    let source=Owned::from_bc4(&raw,Swizzle::SW_64KB_S,SRV,Some(binding))?;
    let mut totals=Totals::default();
    // This ONLY concerns the retained CPU control. No live-device status is inferred.
    let health=if std::ptr::eq(source.original,raw.as_slice()) {
        Health::OriginalAvailable
    } else { Health::Stop };
    let report=match catalog.observe(&mut totals,&source,health) {
        Decision::Original(identity,why) if std::ptr::eq(identity.original,raw.as_slice())=>why,
        _=>return Err(Reason::SourceRejected),
    };
    writeln!(io::stdout().lock(),concat!(
        "{{\"scope\":\"private-offline-C1-{}\",\"reason\":\"{:?}\",\"observed\":{},",
        "\"retained_original\":{},\"stopped\":{},\"effective\":\"BCn-control\",",
        "\"decode_attempted\":0,\"ntc_selected\":0,\"cache_io\":0,\"gpu_proof\":false}}"
    ),corner,report,totals.observed,totals.originals,totals.stopped).map_err(|_|Reason::AssetRead)?;
    Ok(ExitCode::from(3)) // diagnostic HOLD, never report runtime success
}
fn main()->ExitCode {
    run().unwrap_or_else(|e|{eprintln!("HOLD: {e:?}");ExitCode::from(2)})
}

#[cfg(test)] mod tests;
