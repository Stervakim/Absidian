#[cfg(all(target_os="linux",target_arch="x86_64",target_env="gnu"))]
mod real{
    use super::super::*;
    use crate::texture_layout::{Desc,Dimension,Swizzle};
    use std::{cell::{Cell,RefCell},fs::{self,DirBuilder},os::unix::fs::DirBuilderExt,path::PathBuf};
    struct Dir(PathBuf);
    impl Dir {
        fn new(case:&str)->Self{
            let parent=std::env::temp_dir().join(format!("abcent-real-cache-fixture-{}-{case}",std::process::id()));
            DirBuilder::new().mode(0o700).create(&parent).unwrap();
            Self(parent)
        }
        fn bind(&self)->Store{start(true,||Some(self.0.clone())).unwrap()}
    }
    impl Drop for Dir{fn drop(&mut self){fs::remove_dir_all(&self.0).unwrap();}}
    fn fixture()->(Layout,Vec<u8>,Vec<u8>){
        let l=Layout::new(&Desc{width:128,height:64,depth:1,mips:1,element_bytes:16,
            block:4,samples:1,swizzle:Swizzle::SW_64KB_S,dimension:Dimension::Tex2d}).unwrap();
        let linear=(0..8192).map(|i|(i%251) as u8).collect::<Vec<_>>();
        let mut tiled=vec![0u8;l.size as usize];
        l.tile(&mut tiled,0,0,&linear,512,8192).unwrap();
        (l,tiled,linear)
    }
    fn upload(cache:Option<&Store>,layout:&Layout,source:&[u8],fmt:u32,recipe:Digest,calls:&Cell<usize>)->(Vec<u8>,Used){
        let out=RefCell::new(vec![0u8;8192]);
        let (ok,status)=render(cache,||qualify(layout,source,fmt,recipe),|v|{
            out.borrow_mut().copy_from_slice(v);true
        },||{calls.set(calls.get()+1);layout.detile(source,0,0,&mut out.borrow_mut(),512,8192).is_ok()},||Some(out.borrow().to_vec()));
        assert!(ok);
        (out.into_inner(),status)
    }
    #[test]fn indexed_bcn_texture_write_then_reopen_real_hit() {
        let d=Dir::new("hit");let (l,tiled,linear)=fixture();let calls=Cell::new(0);
        let c=d.bind();
        assert_eq!(upload(Some(&c),&l,&tiled,98,[1;32],&calls),(linear.clone(),Used::Written));
        assert_eq!(calls.get(),1);
        assert!(matches!(start(true,||Some(d.0.clone())),Err(Stop::Busy)));
        drop(c);
        let c=d.bind();
        assert_eq!(upload(Some(&c),&l,&tiled,98,[1;32],&calls),(linear,Used::Hit));
        assert_eq!(calls.get(),1);
    }
    #[test]fn disabled_and_bad_layout_never_touch_a_root() {
        let d=Dir::new("off");let (l,tiled,linear)=fixture();let calls=Cell::new(0);
        assert!(matches!(start(false,||panic!("off may not resolve a path")),Err(Stop::Off)));
        assert_eq!(upload(None,&l,&tiled,98,[1;32],&calls),(linear,Used::Original));
        assert!(qualify(&l,&tiled[..tiled.len()-1],98,[1;32]).is_none());
        assert!(qualify(&l,&tiled,2,[1;32]).is_none());
        assert!(qualify(&l,&tiled,71,[1;32]).is_none());
        assert!(qualify(&l,&tiled,98,[0;32]).is_none());
        assert!(fs::read_dir(d.0.clone()).unwrap().next().is_none());
    }
    #[test]fn corrupt_payload_falls_back_once_and_is_not_repaired_by_path(){
        let d=Dir::new("corrupt");let (l,tiled,linear)=fixture();let calls=Cell::new(0);
        let c=d.bind();assert_eq!(upload(Some(&c),&l,&tiled,98,[1;32],&calls).1,Used::Written);drop(c);
        let leaf=d.0.join(NAMESPACE);
        let payload=fs::read_dir(leaf).unwrap().map(|x|x.unwrap().path()).find(|x|x.extension().is_some_and(|p|p=="seg")).unwrap();
        fs::write(&payload,vec![0x31;8192]).unwrap();
        let c=d.bind();
        assert_eq!(upload(Some(&c),&l,&tiled,98,[1;32],&calls),(linear,Used::Rejected(Stop::Corrupt)));
        assert_eq!(calls.get(),2);
        assert_eq!(fs::read(&payload).unwrap(),vec![0x31;8192]);
    }
    #[test]fn authored_bytes_recipe_and_typed_format_all_keyed_no_padding_dependency(){
        let (l,mut tiled,_)=fixture();
        let p=qualify(&l,&tiled,98,[1;32]).unwrap();
        assert_eq!(p.len,8192);
        assert_ne!(p.key,qualify(&l,&tiled,99,[1;32]).unwrap().key);
        assert_ne!(p.key,qualify(&l,&tiled,98,[2;32]).unwrap().key);
        let off=l.offset(0,0,0,0).unwrap() as usize;
        tiled[off]^=1;
        assert_ne!(p.key,qualify(&l,&tiled,98,[1;32]).unwrap().key);
        tiled[off]^=1;
        let mut occupied=vec![false;tiled.len()];
        for y in 0..l.mips[0].height{ for x in 0..l.mips[0].width{
            let i=l.offset(0,x,y,0).unwrap() as usize;occupied[i..i+16].fill(true);
        }}
        let padding=occupied.iter().position(|&x|!x).unwrap();
        tiled[padding]^=1;
        assert_eq!(p.key,qualify(&l,&tiled,98,[1;32]).unwrap().key);
    }
    fn new_test_writer(c:std::sync::Arc<Store>,sender:std::sync::mpsc::Sender<Result<(),Stop>>)
        ->Result<(Writer,std::thread::JoinHandle<()>),Stop>{
        spawn_writer(c,move|r|sender.send(r).unwrap())
    }
    fn enqueue_test_writer(w:&Writer,p:TexturePlan,b:Vec<u8>)->Result<Used,Stop>{w.try_submit(p,b)}
    #[test]fn writer_admits_publishes_and_reopens_real_data() {
        let d=Dir::new("writer");
        let (l,tiled,linear)=fixture();
        let calls=Cell::new(0);
        let store=std::sync::Arc::new(d.bind());
        let row=RefCell::new(vec![0u8;8192]);
        let (receipt_send,receipt)=std::sync::mpsc::channel();
        let (writer,worker)=new_test_writer(std::sync::Arc::clone(&store),receipt_send).unwrap();
        assert_eq!(render_with(Some(&store),||qualify(&l,&tiled,98,[7;32]),|_|false,||{
            calls.set(calls.get()+1);
            l.detile(&tiled,0,0,&mut row.borrow_mut(),512,8192).is_ok()
        },||Some(row.borrow().to_vec()),|_,p,b|writer.try_submit(p,b)),(true,Used::Queued));
        assert_eq!(*row.borrow(),linear);
        assert_eq!(receipt.recv_timeout(std::time::Duration::from_secs(3)).unwrap(),Ok(()));
        drop(writer); worker.join().unwrap(); drop(store);
        let cache=d.bind();
        assert_eq!(upload(Some(&cache),&l,&tiled,98,[7;32],&calls),(linear,Used::Hit));
        assert_eq!(calls.get(),1);
    }
    #[test]fn bounded_writer_queue_refuses_without_waiting_while_disk_lock_held() {
        let d=Dir::new("writer-bound");
        let (l,tiled,linear)=fixture();
        let store=std::sync::Arc::new(d.bind());
        let guard=store.serial.lock().unwrap();
        let (receipt_send,_receipt)=std::sync::mpsc::channel();
        let (writer,worker)=new_test_writer(std::sync::Arc::clone(&store),receipt_send).unwrap();
        let jobs:Vec<_>=(1..=4).map(|i|enqueue_test_writer(&writer,qualify(&l,&tiled,98,[i;32]).unwrap(),linear.clone())).collect();
        assert_eq!(jobs[0],Ok(Used::Queued));
        assert!(jobs.iter().any(|r|*r==Err(Stop::Busy)));
        assert!(jobs.iter().filter(|r|**r==Ok(Used::Queued)).count()<=3);
        drop(guard); drop(writer); worker.join().unwrap();
    }

    #[test]fn valid_other_texture_in_same_bucket_is_occupied_not_corrupt() {
        let d=Dir::new("occupied");
        let (l,tiled,linear)=fixture();
        let c=d.bind();
        let p=qualify(&l,&tiled,98,[9;32]).unwrap();
        c.put(&p,&linear).unwrap();
        let mut other=TexturePlan{key:p.key,len:p.len-16};
        other.key[31]^=1;
        assert!(matches!(c.lookup(&other),Err(Stop::Occupied)));
        assert_eq!(c.lookup(&p).unwrap().as_deref(),Some(linear.as_slice()));
    }

}

#[cfg(all(windows,target_arch="x86_64",target_env="msvc"))]
mod native_owned {
    use super::super::*;
    use crate::texture_layout::{Desc,Dimension,Swizzle};
    use std::{cell::{Cell,RefCell},ffi::OsStr,fs,io,thread,time::Duration};

    const WITNESS:&str="ABCENT_CAV2_OWNED_SYNTHETIC_PROOF";
    const TOKEN:&str="v0010-fresh-local-only";

    #[test]
    #[ignore="explicit native opt-in writes only a new Abcent CAV2 synthetic sandbox"]
    fn native_windows_fresh_write_reopen_lock_corrupt_disabled() {
        assert_eq!(std::env::var_os(WITNESS).as_deref(),Some(OsStr::new(TOKEN)),
            "no native run without the exact synthetic test ticket");
        let parent=os::local_base().expect("ordinary-token LocalAppData");
        let root=parent.join(NAMESPACE);
        fn absent_check(p:&std::path::Path) {
            assert!(matches!(fs::symlink_metadata(p),Err(e) if e.kind()==io::ErrorKind::NotFound),
                "pre-existing test namespace refused; do not clean it automatically");
        }
        absent_check(&root);
        assert!(matches!(start(false,||panic!("off may not resolve a path")),Err(Stop::Off)));
        absent_check(&root);

        let l=Layout::new(&Desc{width:128,height:64,depth:1,mips:1,element_bytes:16,
            block:4,samples:1,swizzle:Swizzle::SW_64KB_S,dimension:Dimension::Tex2d}).unwrap();
        let wanted=(0..8192).map(|i|(i%251) as u8).collect::<Vec<_>>();
        let mut tiled=vec![0u8;l.size as usize];
        l.tile(&mut tiled,0,0,&wanted,512,8192).unwrap();
        let calls=Cell::new(0);
        const RECIPE:Digest=[71;32];
        let key=qualify(&l,&tiled,98,RECIPE).unwrap().key;
        let fill=|cache:Option<&Store>,writer:Option<&Writer>|{
            let out=RefCell::new(vec![0u8;8192]);
            let (ok,status)=render_with(cache,||qualify(&l,&tiled,98,RECIPE),|bytes|{
                if bytes.len()!=8192{return false}
                out.borrow_mut().copy_from_slice(bytes);true
            },||{
                calls.set(calls.get()+1);
                l.detile(&tiled,0,0,&mut out.borrow_mut(),512,8192).is_ok()
            },||Some(out.borrow().to_vec()),|_,p,b|writer.ok_or(Stop::Off)?.try_submit(p,b));
            assert!(ok);assert_eq!(*out.borrow(),wanted);status
        };

        assert_eq!(fill(None,None),Used::Original);
        absent_check(&root);
        let c=std::sync::Arc::new(start(true,||Some(parent.clone())).expect("fresh private held store"));
        let other_parent=parent.clone();
        let waiter=thread::spawn(move||matches!(start(true,||Some(other_parent)),Err(Stop::Busy)));
        assert!(waiter.join().unwrap(),"competing native lease did not return Busy");
        let (receipt_send,receipt)=std::sync::mpsc::channel();
        let (writer,worker)=spawn_writer(std::sync::Arc::clone(&c),move|r|receipt_send.send(r).unwrap()).unwrap();
        assert_eq!(fill(Some(&c),Some(&writer)),Used::Queued);
        assert_eq!(receipt.recv_timeout(Duration::from_secs(8)).expect("native durable-write receipt"),Ok(()));
        assert_eq!(calls.get(),2);
        drop(writer);worker.join().unwrap();drop(c);
        let c=start(true,||Some(parent)).expect("closed and reopened native owner and lease");
        assert_eq!(fill(Some(&c),None),Used::Hit);
        assert_eq!(calls.get(),2);
        let payload=format!("{:02x}.seg",key[0]);
        c.disk.damage_owned_test_payload(&payload,wanted.len()).expect("modify one known synthetic byte only");
        assert_eq!(fill(Some(&c),None),Used::Rejected(Stop::Corrupt));
        assert_eq!(calls.get(),3);
        assert!(matches!(c.lookup(&qualify(&l,&tiled,98,RECIPE).unwrap()),Err(Stop::Corrupt)));
        println!("native_cav2=passed disabled_path_effects=0 native_lock_busy=1 wrote=1 reopened_hit_used=1 corrupt_fallback=1 original_detiles=3");
        // Preserve the fresh synthetic evidence; never clean paths in this test.
    }
}
