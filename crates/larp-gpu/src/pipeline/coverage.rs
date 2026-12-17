//! Read-only bounded check of persisted PSO files for previously drawn keys. This result is
//! never used to authorize a cache hit: the driver's normal PSO validation still applies.
use std::{fs, io::{self, Read}, path::Path};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Status { Verified, Missing, Damaged, Unreadable, Deferred }
pub(super) fn probe(dir:&Path, name:&str, left:&mut u64)->Status {
    fn err(e:io::Error)->Status { if e.kind()==io::ErrorKind::NotFound {Status::Missing} else {Status::Unreadable} }
    if name.len()!=32 || !name.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f')) {return Status::Damaged}
    if *left<32 {return Status::Deferred}
    let shard=dir.join(&name[..2]);
    match fs::symlink_metadata(&shard) { Ok(m) if m.is_dir()=>{}, Ok(_)=>return Status::Unreadable,Err(e)=>return err(e) }
    let path=shard.join(&name[2..]);
    match fs::symlink_metadata(&path) { Ok(m) if m.is_file()=>{}, Ok(_)=>return Status::Unreadable,Err(e)=>return err(e) }
    let mut f=match fs::File::open(path){Ok(x)=>x,Err(e)=>return err(e)};
    let len=match f.metadata(){Ok(m)if m.is_file()=>m.len(),_=>return Status::Unreadable};
    if len<=32 {return Status::Damaged} if len>*left {return Status::Deferred}
    *left-=len;
    let mut hdr=[0u8;32];if f.read_exact(&mut hdr).is_err(){return Status::Unreadable}
    if &hdr[..8]!=b"VICBLOB1" || u64::from_le_bytes(hdr[8..16].try_into().unwrap())!=len-32 {return Status::Damaged}
    let mut h=blake3::Hasher::new();let mut take=f.take(len-32);
    if h.update_reader(&mut take).is_err() || take.limit()!=0 {return Status::Unreadable}
    if h.finalize().as_bytes()[..16]!=hdr[16..] {return Status::Damaged}
    Status::Verified
}