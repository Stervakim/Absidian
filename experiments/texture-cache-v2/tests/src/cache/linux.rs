//! Real filesystem backend for the isolated Linux tests only.
use super::{LIMIT,NAMESPACE,OWNER,Stop};
use std::{ffi::CString,fs::{self,DirBuilder,File,OpenOptions},io::{Read,Write},
    os::{fd::AsRawFd,unix::fs::{DirBuilderExt,MetadataExt,OpenOptionsExt}},path::{Path,PathBuf}};
const EXTRA:i32=0o400000|0o4000; // O_NOFOLLOW | O_NONBLOCK
unsafe extern "C"{
    fn renameat2(fromfd:i32,from:*const i8,tofd:i32,to:*const i8,flags:u32)->i32;
    fn geteuid()->u32;
    fn fstatvfs(fd:i32,out:*mut StatVfs)->i32;
}
#[repr(C)] struct StatVfs{ fields:[u64;11],tail:[i32;6] }
pub(crate) struct Disk{dir:File,root:PathBuf,_owner:Lock}
struct Lock(File);
impl Drop for Lock{fn drop(&mut self){let _=self.0.unlock();}}
fn missing(e:std::io::Error)->Stop{if e.kind()==std::io::ErrorKind::AlreadyExists{Stop::Occupied}else{Stop::Io}}
fn path(dir:&File)->PathBuf{PathBuf::from(format!("/proc/self/fd/{}",dir.as_raw_fd()))}
fn hold(p:&Path)->Result<File,Stop>{
    let d=OpenOptions::new().read(true).custom_flags(EXTRA|0o200000).open(p).map_err(missing)?;
    let m=d.metadata().map_err(missing)?;
    if !m.is_dir()||m.mode()&0o077!=0||m.uid()!=unsafe{geteuid()}{return Err(Stop::Unsafe)}
    Ok(d)
}
fn check_file(f:&File)->Result<(),Stop>{
    let m=f.metadata().map_err(missing)?;
    if m.is_file()&&m.nlink()==1&&m.mode()&0o077==0&&m.uid()==unsafe{geteuid()}{Ok(())}else{Err(Stop::Unsafe)}
}
fn new_file(p:&Path)->Result<File,Stop>{
    let f=OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(EXTRA).open(p).map_err(missing)?;
    check_file(&f)?;Ok(f)
}
pub(crate) fn open(parent:&Path)->Result<Disk,Stop>{
    if !parent.is_absolute()||fs::canonicalize(parent).map_err(missing)?!=parent.to_path_buf(){return Err(Stop::Unsafe)}
    let parent=hold(parent)?;let p=path(&parent).join(NAMESPACE);
    let fresh=match DirBuilder::new().mode(0o700).create(&p){
        Ok(())=>true,Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>false,Err(e)=>return Err(missing(e))
    };
    let dir=hold(&p)?;let root=path(&dir);let marker=root.join(".owner");
    if fresh{
        let mut f=new_file(&marker)?;
        f.write_all(OWNER).and_then(|_|f.sync_all()).map_err(missing)?;
        dir.sync_all().and_then(|_|parent.sync_all()).map_err(missing)?;
    }
    let file=OpenOptions::new().read(true).write(true).custom_flags(EXTRA).open(&marker).map_err(missing)?;
    check_file(&file)?;
    if file.metadata().map_err(missing)?.len()!=OWNER.len() as u64{return Err(Stop::Unsafe)}
    match file.try_lock(){
        Ok(())=>(),Err(std::fs::TryLockError::WouldBlock)=>return Err(Stop::Busy),
        Err(std::fs::TryLockError::Error(_))=>return Err(Stop::Io),
    }
    let mut owner=Lock(file);let mut actual=[0;OWNER.len()];
    owner.0.read_exact(&mut actual).map_err(missing)?;
    if actual!=OWNER{return Err(Stop::Unsafe)}
    Ok(Disk{dir,root,_owner:owner})
}
fn valid(name:&str,stage:bool)->bool{
    name.get(..2).is_some_and(|p|p.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f')))
        && if stage{matches!(name.get(2..),Some(".seg.stage"|".idx.stage"))}
        else {matches!(name.get(2..),Some(".seg"|".idx"))}
}
impl Disk{
    pub(crate) fn read(&self,name:&str,expected:usize)->Result<Option<Vec<u8>>,Stop>{
        if !valid(name,false)||!(1..=LIMIT).contains(&expected){return Err(Stop::Unsafe)}
        let mut f=match OpenOptions::new().read(true).custom_flags(EXTRA).open(self.root.join(name)){
            Ok(f)=>f,Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),Err(e)=>return Err(missing(e))
        };
        check_file(&f)?;
        if f.metadata().map_err(missing)?.len()!=expected as u64{return Err(Stop::Corrupt)}
        let mut out=Vec::new();out.try_reserve_exact(expected).map_err(|_|Stop::Pressure)?;out.resize(expected,0);
        f.read_exact(&mut out).map_err(missing)?;
        if f.read(&mut [0;1]).map_err(missing)?!=0{return Err(Stop::Corrupt)}
        Ok(Some(out))
    }
    pub(crate) fn publish(&self,staged:&str,name:&str,data:&[u8])->Result<(),Stop>{
        if !valid(staged,true)||!valid(name,false)||staged.strip_suffix(".stage")!=Some(name)||
           !(1..=LIMIT).contains(&data.len()){return Err(Stop::Unsafe)}
        match fs::symlink_metadata(self.root.join(name)){
            Ok(_)=>return Err(Stop::Occupied),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>(),
            Err(e)=>return Err(missing(e))
        }
        let mut f=new_file(&self.root.join(staged))?;
        f.write_all(data).and_then(|_|f.sync_all()).map_err(missing)?;
        let x=CString::new(staged).map_err(|_|Stop::Unsafe)?;let y=CString::new(name).map_err(|_|Stop::Unsafe)?;
        let d=self.dir.as_raw_fd();
        if unsafe{renameat2(d,x.as_ptr(),d,y.as_ptr(),1)}!=0{return Err(missing(std::io::Error::last_os_error()))}
        self.dir.sync_all().map_err(missing)
    }
    pub(crate) fn headroom(&self)->bool{
        let mut v=StatVfs{fields:[0;11],tail:[0;6]};
        (unsafe{fstatvfs(self.dir.as_raw_fd(),&mut v)==0})&&v.fields[1].saturating_mul(v.fields[4])>=68*1024*1024
    }
}
