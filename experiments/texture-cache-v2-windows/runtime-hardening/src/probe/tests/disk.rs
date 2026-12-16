//! Exercises the identical runner on real local Linux files. This is not
//! evidence of LockFileEx, NTFS, process kill, or power-failure durability.
use super::{hash,*};
use std::{ffi::CString,fs::{DirBuilder,File,OpenOptions,TryLockError},io::{Read,Seek,Write},
    os::unix::{ffi::OsStrExt,fs::{DirBuilderExt,MetadataExt,OpenOptionsExt}},path::PathBuf};
struct ScratchDir(PathBuf);
struct Writer<'a>{dir:&'a ScratchDir,ids:&'a mut Ids<u64>,cut:bool,se:Option<File>,ix:Option<File>}
fn no_replace(dir:&ScratchDir,staged:&str,final_name:&str)->Result<(),End>{
    unsafe extern "C"{fn renameat2(a:i32,old:*const i8,b:i32,new:*const i8,flags:u32)->i32;}
    let old=CString::new(dir.0.join(staged).as_os_str().as_bytes()).unwrap();
    let new=CString::new(dir.0.join(final_name).as_os_str().as_bytes()).unwrap();
    // Linux x86_64 AT_FDCWD, RENAME_NOREPLACE
    if unsafe{renameat2(-100,old.as_ptr(),-100,new.as_ptr(),1)}==0{return Ok(())}
    if std::io::Error::last_os_error().kind()==std::io::ErrorKind::AlreadyExists{
        Err(End::RenameRefused)
    }else{Err(End::Io)}
}
fn stage(dir:&ScratchDir,name:&str,bytes:&[u8])->File{
    let mut f=OpenOptions::new().create_new(true).read(true).write(true).mode(0o600)
        .open(dir.0.join(name)).unwrap();
    f.write_all(bytes).unwrap();f
}
impl Scratch for Writer<'_>{
    fn stage_segment(&mut self,bytes:&[u8])->Result<(),End>{
        self.se=Some(stage(self.dir,"segment.stage",bytes));Ok(())
    }
    fn flush_segment(&mut self)->Result<(),End>{self.se.as_ref().unwrap().sync_all().map_err(|_|End::Io)}
    fn name_segment(&mut self)->Result<(),End>{
        no_replace(self.dir,"segment.stage","segment.cav2")?;
        self.ids.segment=Some(self.se.as_ref().unwrap().metadata().unwrap().ino());Ok(())
    }
    fn stage_index(&mut self,bytes:&[u8;RECORD])->Result<(),End>{
        if self.cut{return Err(End::Interrupted)}
        self.ix=Some(stage(self.dir,"index.stage",bytes));Ok(())
    }
    fn flush_index(&mut self)->Result<(),End>{self.ix.as_ref().unwrap().sync_all().map_err(|_|End::Io)}
    fn name_index(&mut self)->Result<(),End>{
        no_replace(self.dir,"index.stage","index.cav2")?;
        self.ids.index=Some(self.ix.as_ref().unwrap().metadata().unwrap().ino());Ok(())
    }
    fn verify(&mut self,data:&[u8],index:&[u8;RECORD])->Result<(),End>{
        for (f,want) in [(self.se.as_mut().unwrap(),data),(self.ix.as_mut().unwrap(),index.as_slice())]{
            let mut out=Vec::new();f.rewind().unwrap();f.read_to_end(&mut out).unwrap();
            assert_eq!(out,want);
        }
        Ok(())
    }
}
impl Slot for ScratchDir{
    type Id=u64;
    type Lease<'a>=Rc<File>;
    type Writer<'a>=Writer<'a>;
    fn lock(&self)->Result<Rc<File>,End>{
        let f=OpenOptions::new().read(true).write(true).open(self.0.join(".owner")).unwrap();
        match f.try_lock(){
            Ok(())=>Ok(Rc::new(f)),Err(TryLockError::WouldBlock)=>Err(End::Busy),
            Err(TryLockError::Error(_))=>Err(End::Io)
        }
    }
    fn writer<'a>(&'a self,_:&'a Rc<File>,ids:&'a mut Ids<u64>,cut:bool)->Writer<'a>{
        Writer{dir:self,ids,cut,se:None,ix:None}
    }
    fn read(&self,_:&Rc<File>)->Result<Snapshot<u64>,End>{
        let open=|name:&str|{
            let mut f=match File::open(self.0.join(name)){
                Ok(f)=>f,Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return None,
                Err(e)=>panic!("unexpected fixture read error: {e}"),
            };
            let mut bytes=Vec::new();
            (&mut f).take(256).read_to_end(&mut bytes).unwrap();
            Some((f.metadata().unwrap().ino(),bytes))
        };
        let staged=open("segment.stage");
        if let Some((_,b))=&staged{assert_eq!(b,RETRY)}
        assert!(open("index.stage").is_none());
        Ok(Snapshot{segment:open("segment.cav2"),index:open("index.cav2"),staged:staged.is_some()})
    }
}
#[test]
fn actual_lease_flush_no_clobber_close_and_reopen(){
    let seed=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    for (case,e) in [(Case::Complete,Evidence::ReopenedDurabilityUnknown),(Case::Cut,Evidence::OrphanBlocked),
        (Case::Collision,Evidence::CollisionBlocked)]{
        let d=ScratchDir(std::env::temp_dir().join(format!("abcent-unit-{}-{seed}-{case:?}",std::process::id())));
        DirBuilder::new().mode(0o700).create(&d.0).unwrap();
        drop(stage(&d,".owner",b"CAV2 synthetic-only test"));
        assert_eq!(exercise(Intent::AcknowledgedOn,case,hash,||Ok(&d)),Ok(e));
        drop(d.lock().unwrap());
        // Remove only the tiny fixtures created by this invocation in our new private directory.
        for n in [".owner","index.cav2","segment.cav2","segment.stage"]{
            match std::fs::remove_file(d.0.join(n)){
                Ok(())=>(),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>(),Err(e)=>panic!("{e}")
            }
        }
        std::fs::remove_dir(&d.0).unwrap();
    }
}
