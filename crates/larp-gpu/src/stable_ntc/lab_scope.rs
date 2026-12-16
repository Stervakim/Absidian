// SPDX-License-Identifier: GPL-3.0-or-later
//! Read-only, held file identity inside a disposable owner-only fixed NTFS capsule.
use std::{
    ffi::{OsStr,c_void},fs::{File,OpenOptions},
    io::{Read,Seek}, mem::size_of,
    os::windows::{ffi::OsStrExt,fs::OpenOptionsExt,io::AsRawHandle},
    path::{Path,PathBuf}, ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle,LocalFree,HANDLE},
    Security::{GetAce,GetSecurityDescriptorControl,GetTokenInformation,EqualSid,ACE_HEADER,ACL,
        ACCESS_ALLOWED_ACE,INHERITED_ACE,SE_DACL_PROTECTED,TokenElevation,TokenUser,TOKEN_ELEVATION,
        TOKEN_QUERY,TOKEN_USER},
    System::Threading::{GetCurrentProcess,OpenProcessToken},
};
use crate::dlss::nr::{file_id,local,open_component,resolved_path,same_location,sha256};
use super::lab::Stop;

pub(super) const EXE:&str="abcent-stable620-engineering.exe";
pub(super) const LIB:&str="libntc.dll";
pub(super) const CORE:&str="D3D12Core.dll";
const CWD:&str="empty-cwd";
const CORE_DIR:&str="D3D12";
const ONCE:&str="abcent-stable620.once";
const BACKUP:u32=0x0200_0000;
const NO_FOLLOW:u32=0x0020_0000;

#[link(name="advapi32")]
unsafe extern "system" {
    fn GetSecurityInfo(h:HANDLE,ty:u32,info:u32,owner:*mut *mut c_void,group:*mut *mut c_void,
        dacl:*mut *mut ACL,sacl:*mut *mut ACL,desc:*mut *mut c_void)->u32;
}
#[link(name="kernel32")]
unsafe extern "system" {
    fn GetDriveTypeW(root:*const u16)->u32;
    fn GetVolumeInformationW(root:*const u16,name:*mut u16,name_len:u32,serial:*mut u32,max_name:*mut u32,
        flags:*mut u32,filesystem:*mut u16,fs_len:u32)->i32;
}
struct Token(HANDLE);
impl Drop for Token {fn drop(&mut self){unsafe{CloseHandle(self.0)};}}
struct Security(*mut c_void);
impl Drop for Security {fn drop(&mut self){if !self.0.is_null(){unsafe{LocalFree(self.0)};}}}

pub(super) fn wide(s:&OsStr)->Result<Vec<u16>,Stop>{
    let out:Vec<u16>=s.encode_wide().collect();
    if out.is_empty() || out.len()>240 || out.contains(&0){return Err(Stop("path-length"));}
    Ok(out.into_iter().chain([0]).collect())
}
fn inspect_disk(path:&Path)->Result<(),Stop>{
    let w=wide(path.as_os_str())?;
    let mut fs=[0u16;16];
    // SAFETY: finite null-terminated drive root, writable exact buffers.
    if unsafe{GetDriveTypeW(w.as_ptr())}!=3
       || unsafe{GetVolumeInformationW(w.as_ptr(),null_mut(),0,null_mut(),null_mut(),null_mut(),
                                      fs.as_mut_ptr(),fs.len() as u32)}==0
       || fs[..5]!=[78,84,70,83,0] {return Err(Stop("not-fixed-ntfs"));}
    Ok(())
}
fn token_user()->Result<(Token,Vec<usize>),Stop>{
    let mut h=null_mut();
    // SAFETY: access only our own process token; the output lives through each call.
    if unsafe{OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&mut h)}==0 || h.is_null(){
        return Err(Stop("token"));
    }
    let h=Token(h);
    let mut n=0u32;
    let mut elevation=TOKEN_ELEVATION::default();
    if unsafe{GetTokenInformation(h.0,TokenElevation,(&raw mut elevation).cast(),
                                  size_of::<TOKEN_ELEVATION>() as u32,&mut n)}==0
       || elevation.TokenIsElevated!=0 {return Err(Stop("elevated"));}
    unsafe{GetTokenInformation(h.0,TokenUser,null_mut(),0,&mut n)};
    if n<size_of::<TOKEN_USER>() as u32 || n>65536{return Err(Stop("token-user-size"));}
    let mut data=vec![0usize;(n as usize).div_ceil(size_of::<usize>())];
    if unsafe{GetTokenInformation(h.0,TokenUser,data.as_mut_ptr().cast(),n,&mut n)}==0{
        return Err(Stop("token-user"));
    }
    Ok((h,data))
}
fn owner_only(directory:&Path,held:&File,token_user:&[usize])->Result<(),Stop>{
    // Same exact directory, augmented with READ_CONTROL for DACL inspection.
    let f=OpenOptions::new().access_mode(0x0002_0081).share_mode(1).custom_flags(BACKUP|NO_FOLLOW)
        .open(directory).map_err(|_|Stop("security-handle"))?;
    if id(&f)?!=id(held)? {return Err(Stop("security-file-id"));}
    let sid=unsafe{(*(token_user.as_ptr().cast::<TOKEN_USER>())).User.Sid};
    if sid.is_null(){return Err(Stop("security-sid"));}
    let mut owner=null_mut();let mut acl=null_mut();let mut sd=null_mut();
    // SAFETY: SE_FILE_OBJECT=1, OWNER|DACL fields returned in LocalFree storage.
    let rc=unsafe{GetSecurityInfo(f.as_raw_handle(),1,1|4,&mut owner,null_mut(),&mut acl,null_mut(),&mut sd)};
    let desc=Security(sd);
    if rc!=0 || desc.0.is_null() || owner.is_null() || acl.is_null()
        || unsafe{EqualSid(owner,sid)}==0 {return Err(Stop("security-owner"));}
    let mut flags=0;let mut rev=0;
    if unsafe{GetSecurityDescriptorControl(desc.0,&mut flags,&mut rev)}==0
        || flags&SE_DACL_PROTECTED==0 || unsafe{(*acl).AceCount}!=1 {return Err(Stop("security-dacl"));}
    let mut ace=null_mut();
    if unsafe{GetAce(acl,0,&mut ace)}==0 || ace.is_null(){return Err(Stop("security-ace"));}
    let head=unsafe{&*ace.cast::<ACE_HEADER>()};
    if head.AceType!=0 || head.AceFlags&INHERITED_ACE as u8!=0
       || (head.AceSize as usize)<size_of::<ACCESS_ALLOWED_ACE>() {return Err(Stop("security-ace-shape"));}
    let allow=ace.cast::<ACCESS_ALLOWED_ACE>();
    let who=unsafe{(&raw mut (*allow).SidStart).cast()};
    if unsafe{EqualSid(who,sid)}==0 || unsafe{(*allow).Mask}!=0x001f_01ff {
        return Err(Stop("security-ace-owner-only"));
    }
    Ok(())
}
fn id(f:&File)->Result<[u64;3],Stop> { file_id(f).map_err(|_|Stop("file-id")) }
fn open(path:&Path,is_dir:bool)->Result<File,Stop>{
    let f=open_component(path,is_dir).map_err(|_|Stop("held-path"))?.ok_or(Stop("missing-capsule-input"))?;
    if !same_location(path,&resolved_path(&f).map_err(|_|Stop("final-path"))?){return Err(Stop("redirect"));}
    Ok(f)
}
fn exact(dir:&Path,expected:&[(&str,bool)])->Result<(),Stop>{
    let mut seen=vec![false;expected.len()];
    for e in std::fs::read_dir(dir).map_err(|_|Stop("directory-read"))?{
        let e=e.map_err(|_|Stop("directory-entry"))?;
        let ft=e.file_type().map_err(|_|Stop("directory-kind"))?;
        let i=expected.iter().position(|(n,d)|
            e.file_name()==*n && if *d{ft.is_dir()}else{ft.is_file()}).ok_or(Stop("unexpected-entry"))?;
        if seen[i]{return Err(Stop("duplicate-entry"));}
        seen[i]=true;
    }
    if seen.contains(&false){return Err(Stop("incomplete-capsule"));} Ok(())
}
pub(super) struct Scope{
    root:PathBuf,d3d:PathBuf,cwd:PathBuf,
    _parents:Vec<File>,_d3d:File,_cwd:File,_exe:File,_once:File,
}
impl Scope{
    pub(super) fn acquire(teacher:bool)->Result<Self,Stop> {
        let exe=std::env::current_exe().map_err(|_|Stop("current-exe"))?;
        let root=exe.parent().ok_or(Stop("capsule-root"))?.to_path_buf();
        if !local(&root) || exe.file_name()!=Some(OsStr::new(EXE)) ||
           root.components().skip(2).any(|p|p.as_os_str().to_str().is_none_or(|v|v.ends_with(['.',' ']))) {
            return Err(Stop("not-lab-capsule"));
        }
        let chain:Vec<_>=root.ancestors().collect();
        if chain.len()<2 {return Err(Stop("capsule-root"));} inspect_disk(chain[chain.len()-1])?;
        let (_token,storage)=token_user()?;
        let mut parents=Vec::new();
        for p in chain.into_iter().rev() {parents.push(open(p,true)?);}
        owner_only(&root,parents.last().ok_or(Stop("capsule-root"))?,&storage)?;
        let d3d=root.join(CORE_DIR);
        let dx=open(&d3d,true)?;
        owner_only(&d3d,&dx,&storage)?;
        let cwd=root.join(CWD);
        let wd=open(&cwd,true)?;
        owner_only(&cwd,&wd,&storage)?;
        if !same_location(&cwd,&std::env::current_dir().map_err(|_|Stop("cwd"))?) ||
           !same_location(&cwd,&resolved_path(&wd).map_err(|_|Stop("cwd"))?) {
            return Err(Stop("not-private-cwd"));
        }
        let mut allowed=vec![(EXE,false),(LIB,false),("roughness.ntc",false),("original.bc4",false),
                      (CORE_DIR,true),(CWD,true)];
        if teacher {allowed.push(("authored.r8",false));}
        exact(&root,&allowed)?;
        exact(&d3d,&[(CORE,false)])?; exact(&cwd,&[])?;
        let image=open(&exe,false)?;
        let once=OpenOptions::new().write(true).create_new(true).share_mode(0).custom_flags(NO_FOLLOW)
            .open(root.join(ONCE)).map_err(|_|Stop("one-shot-consumed"))?;
        Ok(Self{root,d3d,cwd,_parents:parents,_d3d:dx,_cwd:wd,_exe:image,_once:once})
    }
    pub(super) fn core(&self)->PathBuf{self.d3d.join(CORE)}
    pub(super) fn vendor(&self)->PathBuf{self.root.join(LIB)}
    pub(super) fn ntex(&self)->PathBuf{self.root.join("roughness.ntc")}
    pub(super) fn original(&self)->PathBuf{self.root.join("original.bc4")}
    pub(super) fn teacher(&self)->PathBuf{self.root.join("authored.r8")}
    pub(super) fn check_dirs(&self)->Result<(),Stop>{
        if id(&open(&self.cwd,true)?)?!=id(&self._cwd)? || id(&open(&self.d3d,true)?)?!=id(&self._d3d)?
            || id(&open(&self.root,true)?)?!=id(self._parents.last().ok_or(Stop("capsule-root"))?)?{
            return Err(Stop("scope-identity-drift"));
        }
        if !same_location(&self.cwd,&std::env::current_dir().map_err(|_|Stop("cwd"))?){
            return Err(Stop("cwd-drift"));
        }
        Ok(())
    }
}
pub(super) struct Pinned { pub(super) path:PathBuf, file:File, identity:[u64;3], bytes:u64 }
impl Pinned{
    pub(super) fn acquire(path:PathBuf,bytes:u64,sha:&str)->Result<Self,Stop>{
        let mut file=open(&path,false)?;
        if file.metadata().map_err(|_|Stop("size"))?.len()!=bytes {return Err(Stop("wrong-size"));}
        if sha256((&mut file).take(bytes+1)).as_deref()!=Some(sha){return Err(Stop("wrong-sha256"));}
        file.rewind().map_err(|_|Stop("input-cursor"))?;
        let identity=id(&file)?;
        let out=Self{path,file,identity,bytes};
        out.at(&out.path)?;
        Ok(out)
    }
    pub(super) fn at(&self,path:&Path)->Result<(),Stop>{
        if !same_location(&self.path,path) || id(&open(path,false)?)?!=self.identity ||
           id(&self.file)?!=self.identity {return Err(Stop("pinned-file-drift"));}
        Ok(())
    }
    pub(super) fn read_input(&mut self)->Result<Vec<u8>,Stop>{
        let mut out=Vec::with_capacity(self.bytes as usize);
        (&mut self.file).take(self.bytes+1).read_to_end(&mut out).map_err(|_|Stop("input-read"))?;
        if out.len()!=self.bytes as usize {return Err(Stop("input-length-drift"));}
        self.at(&self.path)?;
        Ok(out)
    }
}
