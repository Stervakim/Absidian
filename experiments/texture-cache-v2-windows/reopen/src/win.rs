//! Read-only observations. Does not provide publication or cache admission.
use std::{ffi::c_void,fs::{File,OpenOptions},io,
          os::windows::{fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle},
          path::{Path,Component,Prefix},ptr::{null,null_mut}};
use crate::{Digest,ENTRY};

type Handle=*mut c_void;
#[link(name="bcrypt")]
unsafe extern "system" {
    fn BCryptCreateHash(a:Handle,h:*mut Handle,obj:*mut u8,n:u32,secret:*const u8,s:u32,f:u32)->i32;
    fn BCryptHashData(h:Handle,p:*const u8,n:u32,f:u32)->i32;
    fn BCryptFinishHash(h:Handle,p:*mut u8,n:u32,f:u32)->i32;
    fn BCryptDestroyHash(h:Handle)->i32;
}
struct Hash(Handle);
impl Drop for Hash {
    fn drop(&mut self){unsafe{BCryptDestroyHash(self.0)};}
}
/// Standard SHA-256; this diagnostic caps input to the cache entry bound.
pub fn sha256(data:&[u8])->Option<Digest> {
    if data.len() as u64>ENTRY{return None;}
    let mut h=null_mut();
    // Microsoft SHA-256 pseudo-handle (bcrypt.h), same as the pinned project.
    if unsafe{BCryptCreateHash(65 as Handle,&mut h,null_mut(),0,null(),0,0)}<0 || h.is_null(){return None;}
    let hash=Hash(h);
    if unsafe{BCryptHashData(hash.0,data.as_ptr(),data.len() as u32,0)}<0{return None;}
    let mut d=[0;32];
    if unsafe{BCryptFinishHash(hash.0,d.as_mut_ptr(),32,0)}<0{return None;}
    Some(d)
}

#[repr(C)]
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct ObservedId { pub volume:u64, pub file:[u8;16] }
#[link(name="kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandleEx(h:Handle,class:i32,d:*mut c_void,bytes:u32)->i32;
}
pub fn observe_id(file:&File)->io::Result<ObservedId>{
    let mut id=ObservedId{volume:0,file:[0;16]};
    // Documented FileIdInfo (18), FILE_ID_INFO: ULONGLONG + FILE_ID_128.
    if unsafe{GetFileInformationByHandleEx(file.as_raw_handle(),18,
        (&mut id as *mut ObservedId).cast(),std::mem::size_of::<ObservedId>() as u32)}==0 {
        return Err(io::Error::last_os_error());
    }
    if id.file==[0;16]{return Err(io::Error::other("no usable file identity"));}
    Ok(id)
}

/// Existing directory ONLY. The observations are not a handle-relative
/// custody guarantee: the caller must not use this to create/retire files.
pub fn observe_dirs(path:&Path)->io::Result<Vec<(File,ObservedId)>>{
    const BACKUP_SEMANTICS:u32=0x0200_0000;
    const OPEN_REPARSE_POINT:u32=0x0020_0000;
    const REPARSE:u32=0x400;
    let invalid=||io::Error::other("unsupported namespace");
    let mut cs=path.components();
    if !matches!(cs.next(),Some(Component::Prefix(x)) if matches!(x.kind(),Prefix::Disk(_)))
        || cs.next()!=Some(Component::RootDir) || cs.any(|c|!matches!(c,Component::Normal(_))) {
        return Err(invalid());
    }
    let ancestors:Vec<_>=path.ancestors().take(65).collect();
    if ancestors.len()>64{return Err(invalid());}
    let mut out:Vec<(File,ObservedId)>=Vec::new();
    for p in ancestors.into_iter().rev(){
        if !p.is_absolute(){continue;}
        let f=OpenOptions::new().read(true).share_mode(1)
            .custom_flags(BACKUP_SEMANTICS|OPEN_REPARSE_POINT).open(p)?;
        let m=f.metadata()?;
        if !m.is_dir() || m.file_attributes() & REPARSE!=0{return Err(invalid());}
        let id=observe_id(&f)?;
        if out.first().is_some_and(|x| x.1.volume!=id.volume){return Err(invalid());}
        out.push((f,id));
    }
    if out.is_empty(){return Err(invalid());}
    Ok(out)
}

pub use crate::lease::LockError;
use crate::lease::{FinalLease,LockOps};

// System ABI OVERLAPPED, Offset/OffsetHigh union branch (byte zero).
#[repr(C)]
struct Overlapped { internal:usize, internal_high:usize, offset:u32, offset_high:u32, event:Handle }
impl Overlapped { fn at_zero()->Self {Self{internal:0,internal_high:0,offset:0,offset_high:0,event:null_mut()}} }
#[link(name="kernel32")]
unsafe extern "system" {
    fn LockFileEx(h:Handle,flags:u32,reserved:u32,low:u32,high:u32,ov:*mut Overlapped)->i32;
    fn UnlockFileEx(h:Handle,reserved:u32,low:u32,high:u32,ov:*mut Overlapped)->i32;
}
struct LockFile(File);
impl LockOps for LockFile {
    fn acquire(&self)->io::Result<()> {
        // File is opened synchronously inside this module, never from a raw or
        // caller-provided overlapped handle. Fixed exclusive byte 0, no waiting.
        let mut ov=Overlapped::at_zero();
        if unsafe{LockFileEx(self.0.as_raw_handle(),3,0,1,0,&mut ov)}==0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    fn release(&self)->io::Result<()> {
        let mut ov=Overlapped::at_zero();
        if unsafe{UnlockFileEx(self.0.as_raw_handle(),0,1,0,&mut ov)}==0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct ScratchLock(FinalLease<LockFile>);
impl ScratchLock {
    pub fn observed_id(&self)->io::Result<ObservedId> { observe_id(&self.0.owner().0) }
}

/// Diagnostic lock ONLY: caller must independently own and authorize the already
/// existing scratch namespace. Nothing may promote this to cache readiness.
/// No create, truncate, marker removal, file replacement or migration.
pub fn try_existing_scratch_lock(path:&Path,expected:ObservedId)->Result<ScratchLock,LockError> {
    let bad=||LockError::Io(io::Error::other("unexpected scratch marker"));
    if path.file_name()!=Some(std::ffi::OsStr::new(".owner")){return Err(bad());}
    let _ancestors=observe_dirs(path.parent().ok_or_else(bad)?).map_err(LockError::Io)?;
    // No FILE_FLAG_OVERLAPPED. Allow another participant to open for lock
    // contention; deny delete/rename sharing for this handle.
    let f=OpenOptions::new().read(true).write(true).share_mode(3)
        .custom_flags(0x0020_0000).open(path).map_err(LockError::Io)?;
    let m=f.metadata().map_err(LockError::Io)?;
    if !m.is_file() || m.file_attributes()&0x400!=0
       || observe_id(&f).map_err(LockError::Io)?!=expected {return Err(bad());}
    FinalLease::try_new(LockFile(f)).map(ScratchLock)
}

// Call only after scope verified the held marker. Do not select or reopen
// any path here: LockFileEx and the marker read operate on the same handle.
#[cfg(feature="scratch-diagnostic")]
impl ScratchLock {
    pub(crate) fn try_held(file:File,expected:ObservedId,content:&[u8])->Result<Self,LockError>{
        use std::io::Read;
        let bad=||LockError::Io(io::Error::other("unexpected held marker"));
        if observe_id(&file).map_err(LockError::Io)?!=expected {return Err(bad());}
        let held=FinalLease::try_new(LockFile(file)).map(Self)?;
        let mut bytes=Vec::with_capacity(content.len()+1);
        (&held.0.owner().0).take(content.len() as u64+1)
            .read_to_end(&mut bytes).map_err(LockError::Io)?;
        if bytes!=content{return Err(bad());}
        Ok(held)
    }
}
#[cfg(feature="scratch-diagnostic")]
const _:()=assert!(std::mem::size_of::<Overlapped>()==32);
