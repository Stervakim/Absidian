//! Single-use, synthetic Win32 verification, never an engine or cache adapter.
use crate::{
    ledger::{End,Intent,RECORD,Scratch},probe::{self,Case,Ids,Slot,Snapshot},
    scope::{Scope,Zone,OWNER},win::{self,ObservedId,ScratchLock},
};
use std::{fs::File,io::{Read,Seek,SeekFrom,Write},mem::{size_of,offset_of},
    os::windows::{fs::MetadataExt,io::AsRawHandle}};
use windows_sys::Win32::Storage::FileSystem::*;

pub fn run_scratch_diagnostic()->u8{
    let argv:Vec<_>=std::env::args_os().skip(1).take(2).collect();
    let Some(args)=argv.iter().map(|s|s.to_str()).collect::<Option<Vec<_>>>() else{return 64};
    if !probe::opt_in(&args){return 64}
    // Known-answer check before scope creation. No external input or payload.
    if !probe::hash_ok(win::sha256){return 65}
    let scope=match Scope::fresh(){
        Ok(s)=>s,Err(e)=>{eprintln!("CAV2 scope {e:?}");return 66}
    };
    for (code,case) in [(67,Case::Complete),(68,Case::Cut),(69,Case::Collision)]{
        let slot=match scope.case(case){
            Ok(d)=>d,Err(e)=>{eprintln!("CAV2 {case:?} establish {e:?}");return code}
        };
        match probe::exercise(Intent::AcknowledgedOn,case,win::sha256,||Ok(&slot)){
            Ok(e)=>println!("CAV2 {case:?} {e:?}"),
            Err(e)=>{eprintln!("CAV2 {case:?} verify {e:?}");return code}
        }
    }
    println!("CAV2 synthetic-only; durability=unknown; engine=off");
    0
}

struct Admitted<'a>{zone:&'a Zone<'a>,lease:&'a ScratchLock}
impl Admitted<'_>{
    fn recheck(&self)->Result<(),End>{
        self.zone.dir()?;
        if self.lease.observed_id().ok()!=Some(self.zone.marker){return Err(End::Admission)}
        drop(self.zone.owner()?);
        Ok(())
    }
    fn dir(&self)->Result<&File,End>{self.zone.dir()}
}
pub(crate) struct Tx<'a>{
    index:Option<Pending>,segment:Option<Pending>,checked:Admitted<'a>,
    expected:&'a mut Ids<ObservedId>,cut:bool,
}
impl Slot for Zone<'_>{
    type Id=ObservedId;
    type Lease<'a>=ScratchLock where Self:'a;
    type Writer<'a>=Tx<'a> where Self:'a;
    fn lock(&self)->Result<ScratchLock,End>{
        ScratchLock::try_held(self.owner()?,self.marker,OWNER).map_err(|e|match e{
            win::LockError::Busy=>End::Busy,win::LockError::Io(e)=>io_error(e)
        })
    }
    fn writer<'a>(&'a self,lease:&'a ScratchLock,expected:&'a mut Ids<ObservedId>,cut:bool)->Tx<'a>{
        Tx{index:None,segment:None,checked:Admitted{zone:self,lease},expected,cut}
    }
    fn read(&self,lease:&ScratchLock)->Result<Snapshot<ObservedId>,End>{
        let checked=Admitted{zone:self,lease};
        checked.recheck()?;
        // Simultaneously pin both names, without sharing write or delete.
        let mut i=self.open_read("index.cav2")?;
        let mut s=self.open_read("segment.cav2")?;
        let mut t=self.open_read("segment.stage")?;
        if self.open_read("index.stage")?.is_some(){return Err(End::Verify)}
        let get=|f:&mut File,n:usize|->Result<(ObservedId,Vec<u8>),End>{
            let id=self.audit(f)?;
            if f.metadata().map_err(io_error)?.len()!=n as u64{return Err(End::Verify)}
            let mut out=Vec::with_capacity(n+1);
            f.take(n as u64+1).read_to_end(&mut out).map_err(io_error)?;
            if out.len()!=n||self.audit(f)?!=id{return Err(End::Verify)}
            Ok((id,out))
        };
        let index=i.as_mut().map(|f|get(f,RECORD)).transpose()?;
        let segment=s.as_mut().map(|f|get(f,probe::DATA.len())).transpose()?;
        if let Some(f)=&mut t{
            let (id,bytes)=get(f,probe::RETRY.len())?;
            if bytes!=probe::RETRY||segment.as_ref().is_some_and(|s|s.0==id)||
                index.as_ref().is_some_and(|i|i.0==id){return Err(End::Verify)}
        }
        checked.recheck()?;
        Ok(Snapshot{staged:t.is_some(),segment,index})
    }
}
struct Pending{file:File,id:Option<ObservedId>,rename_attempted:bool}
impl Drop for Pending{
    fn drop(&mut self){
        // Only delete this verified owned temp before any rename attempt;
        // never delete by path, unlink an ambiguous file or prune an orphan.
        if !self.rename_attempted && self.id.is_some() && win::observe_id(&self.file).ok()==self.id{
            let info=FILE_DISPOSITION_INFO{DeleteFile:true};
            unsafe{SetFileInformationByHandle(self.file.as_raw_handle(),FileDispositionInfo,
                (&info as *const FILE_DISPOSITION_INFO).cast(),size_of::<FILE_DISPOSITION_INFO>() as u32);}
        }
    }
}
fn io_error(e:std::io::Error)->End{
    eprintln!("CAV2 file IO win32={:?}",e.raw_os_error());
    End::Io
}
impl Pending{
    fn stage(root:&Admitted,name:&str,data:&[u8])->Result<Self,End>{
        root.recheck()?;
        if !matches!(name,"segment.stage"|"index.stage"){return Err(End::Admission)}
        let f=root.zone.stage(name)?;
        let mut out=Self{file:f,id:None,rename_attempted:false};
        let meta=out.file.metadata().map_err(io_error)?;
        let mut i:BY_HANDLE_FILE_INFORMATION=unsafe{std::mem::zeroed()};
        let ok=unsafe{GetFileInformationByHandle(out.file.as_raw_handle(),&mut i)}!=0;
        let file_id=win::observe_id(&out.file).map_err(io_error)?;
        if !ok||i.nNumberOfLinks!=1||!meta.is_file()||meta.len()!=0
            ||meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0||file_id.volume!=root.zone.marker.volume{
            return Err(End::Admission)
        }
        out.id=Some(file_id);
        out.file.write_all(data).map_err(io_error)?;
        Ok(out)
    }
    fn flush(&self)->Result<(),End>{
        if unsafe{FlushFileBuffers(self.file.as_raw_handle())}==0{return Err(io_error(std::io::Error::last_os_error()))}Ok(())
    }
    fn publish(&mut self,root:&Admitted,name:&str)->Result<(),End>{
        root.recheck()?;
        if !matches!(name,"segment.cav2"|"index.cav2"){return Err(End::Admission)}
        let u:Vec<u16>=name.encode_utf16().chain([0]).collect();
        let offset=offset_of!(FILE_RENAME_INFO,FileName);
        let len=offset+u.len()*2;
        let mut storage=vec![0usize;len.max(size_of::<FILE_RENAME_INFO>()).div_ceil(size_of::<usize>())];
        let p=storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        unsafe{
            (*p).RootDirectory=root.dir()?.as_raw_handle();
            (*p).FileNameLength=((u.len()-1)*2) as u32;
            // Union and rest of padding are zero from storage: ReplaceIfExists=false.
            std::ptr::copy_nonoverlapping(u.as_ptr(),p.cast::<u8>().add(offset).cast(),u.len());
        }
        if root.zone.audit(&self.file)?!=self.id.ok_or(End::Verify)?{return Err(End::Verify)}
        self.rename_attempted=true; // Unknown result must not lead to unlink.
        if unsafe{SetFileInformationByHandle(self.file.as_raw_handle(),FileRenameInfo,p.cast(),len as u32)}==0{
            let e=std::io::Error::last_os_error();
            return Err(if matches!(e.raw_os_error(),Some(80|183)){End::RenameRefused}else{io_error(e)})
        }
        if root.zone.audit(&self.file)?!=self.id.ok_or(End::Verify)?{return Err(End::Verify)}
        self.flush()
    }
    fn check_bytes(&mut self,want:&[u8])->Result<(),End>{
        self.file.seek(SeekFrom::Start(0)).map_err(io_error)?;
        let mut read=Vec::with_capacity(want.len()+1);
        (&mut self.file).take(want.len() as u64+1).read_to_end(&mut read).map_err(io_error)?;
        if read!=want{return Err(End::Verify)}
        Ok(())
    }
}
impl Scratch for Tx<'_>{
    fn stage_segment(&mut self,bytes:&[u8])->Result<(),End>{
        self.segment=Some(Pending::stage(&self.checked,"segment.stage",bytes)?);Ok(())
    }
    fn flush_segment(&mut self)->Result<(),End>{self.segment.as_ref().ok_or(End::Verify)?.flush()}
    fn name_segment(&mut self)->Result<(),End>{
        let file=self.segment.as_mut().ok_or(End::Verify)?;
        file.publish(&self.checked,"segment.cav2")?;
        self.expected.segment=file.id;
        Ok(())
    }
    fn stage_index(&mut self,index:&[u8;RECORD])->Result<(),End>{
        // Deterministic interruption directly after segment publication.
        // Leave that immutable segment alone, never synthesize an index on replay.
        if self.cut{return Err(End::Interrupted)}
        self.index=Some(Pending::stage(&self.checked,"index.stage",index)?);Ok(())
    }
    fn flush_index(&mut self)->Result<(),End>{self.index.as_ref().ok_or(End::Verify)?.flush()}
    fn name_index(&mut self)->Result<(),End>{
        let file=self.index.as_mut().ok_or(End::Verify)?;
        file.publish(&self.checked,"index.cav2")?;
        self.expected.index=file.id;
        Ok(())
    }
    fn verify(&mut self,data:&[u8],index:&[u8;RECORD])->Result<(),End>{
        self.checked.recheck()?;
        self.index.as_mut().ok_or(End::Verify)?.check_bytes(index)?;
        self.segment.as_mut().ok_or(End::Verify)?.check_bytes(data)
    }
}
