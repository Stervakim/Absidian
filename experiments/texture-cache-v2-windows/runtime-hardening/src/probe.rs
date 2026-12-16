//! Synthetic-only verification. This module cannot select an engine route.
#![allow(dead_code)]
use crate::{ledger::{self,End,Intent,Scratch,RECORD},Digest,diagnostic_valid};

#[cfg(all(test,target_os="linux"))]
mod tests;

pub(crate) const DATA:&[u8]=b"abcent-cav2-synthetic-segment-v1\x00\x80\xff\n";
pub(crate) const KEY:Digest=[23,100,225,124,86,227,253,235,163,19,161,48,138,135,125,83,110,135,187,190,248,105,238,152,185,192,215,63,55,71,140,115];
pub(crate) const RETRY:&[u8]=b"must-not-replace";
const PAYLOAD_SHA:Digest=[191,124,62,165,166,161,149,50,49,118,135,130,36,25,52,231,18,227,34,38,120,127,249,236,15,237,53,166,181,153,122,212];
const RECORD_SHA:Digest=[100,157,43,231,41,102,217,212,93,249,244,151,87,105,208,201,94,90,251,214,66,144,51,113,188,14,180,91,113,96,39,41];
type Hash=fn(&[u8])->Option<Digest>;

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(crate) enum Case {Complete,Cut,Collision}
#[derive(Debug,PartialEq,Eq)]
pub(crate) enum Evidence {ReopenedDurabilityUnknown,OrphanBlocked,CollisionBlocked}
#[derive(Default)]
pub(crate) struct Ids<I> {pub segment:Option<I>,pub index:Option<I>}
#[derive(Clone,Default)]
pub(crate) struct Snapshot<I> {
    pub staged:bool,pub segment:Option<(I,Vec<u8>)>,pub index:Option<(I,Vec<u8>)>
}
pub(crate) trait Slot {
    type Id:Copy+Eq;
    type Lease<'a>:Clone where Self:'a;
    type Writer<'a>:Scratch where Self:'a;
    fn lock(&self)->Result<Self::Lease<'_>,End>;
    fn writer<'a>(&'a self,lease:&'a Self::Lease<'_>,expected:&'a mut Ids<Self::Id>,cut:bool)->Self::Writer<'a>;
    fn read(&self,lease:&Self::Lease<'_>)->Result<Snapshot<Self::Id>,End>;
}

pub(crate) fn approved_image(path:&str)->bool {
    let Some(nonce)=path.strip_prefix("D:\\Abcent-CAV2-Lab-")
        .and_then(|s|s.strip_suffix("\\abcent-cav2-probe.exe")) else{return false};
    nonce.len()==32 && nonce.bytes().any(|b|b!=b'0') &&
        nonce.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))
}

// Independently pinned payload and complete outer index: even a valid,
// recomputed inner CRC/SHA and attacker-chosen key cannot pick the fixture.
fn classify<I:Copy+Eq>(ids:&Ids<I>,d:&Snapshot<I>,hash:Hash)->Result<Evidence,End>{
    let Some((segment_id,data))=&d.segment else{return Err(End::Verify)};
    if ids.segment!=Some(*segment_id) || data!=DATA || hash(data)!=Some(PAYLOAD_SHA){
        return Err(End::Verify)
    }
    let Some((index_id,record))=&d.index else{
        return if ids.index.is_none() && !d.staged{Ok(Evidence::OrphanBlocked)}else{Err(End::Verify)}
    };
    if ids.index!=Some(*index_id) || index_id==segment_id || record.len()!=RECORD
        || &record[..8]!=b"CAV2\x01\0\0\0" || hash(record)!=Some(RECORD_SHA)
        || !diagnostic_valid(&record[8..],data,KEY,PAYLOAD_SHA,DATA.len() as u64,hash){
        return Err(End::Verify)
    }
    Ok(if d.staged{Evidence::CollisionBlocked}else{Evidence::ReopenedDurabilityUnknown})
}

fn expect_busy(slot:&impl Slot)->Result<(),End>{
    match slot.lock(){Err(End::Busy)=>Ok(()),Err(e)=>Err(e),Ok(_)=>Err(End::Verify)}
}
pub(crate) fn hash_ok(hash:Hash)->bool{
    hash(DATA)==Some(PAYLOAD_SHA) && hash(b"abcent/cav2/private/synthetic-v1")==Some(KEY)
}
pub(crate) fn exercise<'a,S:Slot+'a>(intent:Intent,case:Case,hash:Hash,
    open:impl FnOnce()->Result<&'a S,End>)->Result<Evidence,End>{
    if !matches!(intent,Intent::AcknowledgedOn){return Err(End::Off)}
    if !hash_ok(hash){
        return Err(End::Invalid)
    }
    let slot=open()?;
    let owner=slot.lock()?;
    let guard=owner.clone();
    let mut ids=Ids{segment:None,index:None};
    let status=ledger::write_one(intent,KEY,DATA,hash,||Ok(slot.writer(&owner,&mut ids,case==Case::Cut)));
    match (&case,status){
        (Case::Cut,End::Interrupted)|(Case::Complete|Case::Collision,End::DurabilityUnknown)=>(),
        (_,End::Interrupted|End::DurabilityUnknown)=>return Err(End::Verify),
        (_,err)=>return Err(err),
    }
    if case==Case::Collision {
        // Deliberately different bytes. The second rename must not replace the first.
        let mut other=Ids{segment:None,index:None};
        let retry=ledger::write_one(Intent::AcknowledgedOn,KEY,RETRY,hash,
            ||Ok(slot.writer(&owner,&mut other,false)));
        match retry{End::RenameRefused if other.segment.is_none()&&other.index.is_none()=>(),
            End::Collision=>return Err(End::Collision),End::Io=>return Err(End::Io),_=>return Err(End::Verify)}
    }
    drop(owner);
    // Last independent reader clone must still bar a second native handle.
    expect_busy(slot)?;
    drop(guard);
    // New lease + fresh file objects, not a seek of the writer's old handles.
    let reader=slot.lock()?;
    expect_busy(slot)?;
    let snapshot=slot.read(&reader)?;
    let observed=classify(&ids,&snapshot,hash)?;
    drop(reader);
    match (case,&observed){
        (Case::Complete,Evidence::ReopenedDurabilityUnknown)|
        (Case::Cut,Evidence::OrphanBlocked)|
        (Case::Collision,Evidence::CollisionBlocked)=>Ok(observed),
        _=>Err(End::Verify),
    }
}

// Deliberately not a general command-line parser. Restricted ASCII, one
// fixed executable pattern + one flag. The native scope opens/cross-checks
// the actual executable path later; no trust is placed in received argv[0].
pub(crate) const INVOCATION_LIMIT:usize=160;
pub(crate) fn enter(raw:&[u8], policy:impl FnOnce()->bool,
    hook:impl FnOnce(), run:impl FnOnce(&str)->u8)->u8{
    if raw.len()>=INVOCATION_LIMIT{return 64}
    let Some(argv0)=core::str::from_utf8(raw).ok()
        .and_then(|s|s.strip_suffix(" --scratch-cav2-once")) else{return 64};
    let path=argv0.strip_prefix('"').and_then(|s|s.strip_suffix('"')).unwrap_or(argv0);
    if !approved_image(path){return 64}
    if !policy(){return 71}
    hook();
    run(path)
}
