use super::*;
use std::cell::{Cell,RefCell};
use std::rc::Rc;
#[link(name="crypto")]
unsafe extern "C" { fn SHA256(input:*const u8,len:usize,out:*mut u8)->*mut u8; }
fn hash(data:&[u8])->Option<Digest>{
    let mut out=[0;32];
    (unsafe{SHA256(data.as_ptr(),data.len(),out.as_mut_ptr())}==out.as_mut_ptr()).then_some(out)
}

#[test]
fn operator_must_opt_in_once_under_only_a_reserved_fresh_parent() {
    let good="D:\\Abcent-CAV2-Lab-0f65b09f1052de22c97abb239f98143d\\abcent-cav2-probe.exe";
    assert!(approved_image(good));
    for s in [good.replace("D:","C:"),good.replace("Lab-","Lab-..\\"),
        good.replace("0f65","ABC1"),good.replace("0f65",""),good.replace("abcent-cav2","vodka"),
        good.replace("0f65","0:65"),good.replace("0f65","0/65"),format!("{}:ads",good),
        format!("\\\\?\\{}",good),good.replace("0f65b09f1052de22c97abb239f98143d","00000000000000000000000000000000")]{
        assert!(!approved_image(&s),"{s}");
    }
}
#[derive(Default)]
struct Disk {
    lock:Cell<bool>, locks:Cell<u32>, disk:RefCell<Snapshot<u32>>,
    rival_error:Cell<bool>, broken_lock:Cell<bool>, corrupt:Cell<bool>, allow_overwrite:Cell<bool>,
    stage_collision:Cell<bool>,refuse_reopen:Cell<bool>,reads:Cell<usize>, flushes:Cell<usize>
}
struct Held<'a>(&'a Disk);
impl Drop for Held<'_>{fn drop(&mut self){self.0.lock.set(false);}}
struct Tx<'a>{disk:&'a Disk,expected:&'a mut Ids<u32>,cut:bool,pending:Vec<u8>}
impl Scratch for Tx<'_>{
    fn stage_segment(&mut self,b:&[u8])->Result<(),End>{
        if self.disk.stage_collision.get() && self.disk.disk.borrow().segment.is_some(){
            self.disk.disk.borrow_mut().staged=true;return Err(End::Collision)
        }
        self.pending=b.to_vec();Ok(())
    }
    fn flush_segment(&mut self)->Result<(),End>{self.disk.flushes.set(self.disk.flushes.get()+1);Ok(())}
    fn name_segment(&mut self)->Result<(),End>{
        let mut d=self.disk.disk.borrow_mut();
        if d.segment.is_some() && !self.disk.allow_overwrite.get(){d.staged=true;return Err(End::RenameRefused)}
        d.segment=Some((11,self.pending.clone()));self.expected.segment=Some(11);Ok(())
    }
    fn stage_index(&mut self,i:&[u8;RECORD])->Result<(),End>{
        if self.cut{return Err(End::Interrupted)}
        self.pending=i.to_vec();Ok(())
    }
    fn flush_index(&mut self)->Result<(),End>{self.flush_segment()}
    fn name_index(&mut self)->Result<(),End>{
        self.disk.disk.borrow_mut().index=Some((12,self.pending.clone()));self.expected.index=Some(12);Ok(())
    }
    fn verify(&mut self,b:&[u8],i:&[u8;RECORD])->Result<(),End>{
        let d=self.disk.disk.borrow();
        assert_eq!(d.segment.as_ref().unwrap().1,b);assert_eq!(d.index.as_ref().unwrap().1,i);Ok(())
    }
}
impl Slot for Disk {
    type Id=u32;
    type Lease<'a>=Rc<Held<'a>>;
    type Writer<'a>=Tx<'a>;
    fn lock(&self)->Result<Self::Lease<'_>,End>{
        self.locks.set(self.locks.get()+1);
        if self.lock.get() && !self.broken_lock.get(){return Err(if self.rival_error.get(){End::Io}else{End::Busy})}
        if self.refuse_reopen.get() && self.locks.get()>1{return Err(End::Io)}
        self.lock.set(true);Ok(Rc::new(Held(self)))
    }
    fn writer<'a>(&'a self,_:&'a Self::Lease<'_>,expected:&'a mut Ids<u32>,cut:bool)->Self::Writer<'a>{
        assert!(self.lock.get());Tx{disk:self,expected,cut,pending:vec![]}
    }
    fn read(&self,_:&Self::Lease<'_>)->Result<Snapshot<u32>,End>{
        assert!(self.lock.get());self.reads.set(self.reads.get()+1);
        let mut d=self.disk.borrow().clone();
        if self.corrupt.get(){d.segment.as_mut().unwrap().1[0]^=1}
        Ok(d)
    }
}
#[test]
fn off_unknown_and_bad_hash_do_not_open() {
    for intent in [Intent::Off,Intent::Unknown]{
        assert_eq!(exercise::<Disk>(intent,Case::Complete,|_|panic!(),||panic!()),Err(End::Off))
    }
    assert_eq!(exercise::<Disk>(Intent::AcknowledgedOn,Case::Complete,|_|Some([1;32]),||panic!()),Err(End::Invalid));
}
#[test]
fn handoff_and_restart_and_collision_do_not_claim_durability(){
    for (case,out,flush) in [(Case::Complete,Evidence::ReopenedDurabilityUnknown,2),
        (Case::Cut,Evidence::OrphanBlocked,1),(Case::Collision,Evidence::CollisionBlocked,3)] {
        let d=Disk::default();
        assert_eq!(exercise(Intent::AcknowledgedOn,case,hash,||Ok(&d)),Ok(out));
        assert_eq!(d.flushes.get(),flush);assert!(!d.lock.get());
        assert_eq!(d.locks.get(),4);assert_eq!(d.reads.get(),1);
        assert_eq!(crate::route(true),crate::Route::Original);
    }
}
#[test]
fn wrong_lock_result_io_reopen_or_changed_content_never_pass() {
    for fault in 0..5{
        let d=Disk::default();
        let f=[&d.rival_error,&d.broken_lock,&d.refuse_reopen,&d.corrupt,&d.allow_overwrite][fault];f.set(true);
        assert_eq!(exercise(Intent::AcknowledgedOn,if fault==4{Case::Collision}else{Case::Complete},hash,||Ok(&d)),
            Err(if fault==0||fault==2{End::Io}else{End::Verify}));
        if fault<3 {assert_eq!(d.reads.get(),0)}
    }
}
fn sample()->(Ids<u32>,Snapshot<u32>){
    let d=Disk::default();exercise(Intent::AcknowledgedOn,Case::Complete,hash,||Ok(&d)).unwrap();
    (Ids{segment:Some(11),index:Some(12)},d.disk.into_inner())
}
#[test]
fn full_mutation_record_and_segment_truncation_tail_alias_and_id_swap(){
    let (ids,d)=sample();
    for index in [true,false]{
        let n=if index{RECORD}else{DATA.len()};
        for i in 0..n+3 {
            let mut s=d.clone();
            let entry=if index{&mut s.index}else{&mut s.segment}.as_mut().unwrap();
            if i<n {entry.1[i]^=1}
            else if i==n {entry.1.push(0)}
            else if i==n+1 {entry.1.pop();}
            else{entry.0=99}
            assert_eq!(classify(&ids,&s,hash),Err(End::Verify));
        }
    }
    let mut same=d.clone();same.index.as_mut().unwrap().0=11;
    assert_eq!(classify(&Ids{segment:Some(11),index:Some(11)},&same,hash),Err(End::Verify));
    let mut stale=d;stale.staged=true;
    assert_eq!(classify(&ids,&stale,hash),Ok(Evidence::CollisionBlocked));
}
#[test]
fn missing_or_torn_names_never_become_a_successful_reopen(){
    let (ids,d)=sample();
    let mut s=d.clone();s.index=None;
    assert_eq!(classify(&ids,&s,hash),Err(End::Verify));
    let mut s=d;s.segment=None;
    assert_eq!(classify(&ids,&s,hash),Err(End::Verify));
    assert_eq!(classify(&ids,&Snapshot::default(),hash),Err(End::Verify));
}
#[test]
fn existing_stage_is_not_proof_that_rename_would_refuse_replacement(){
    let d=Disk::default();
    d.stage_collision.set(true);
    assert_eq!(exercise(Intent::AcknowledgedOn,Case::Collision,hash,||Ok(&d)),Err(End::Collision));
    assert_eq!(d.reads.get(),0);
}

#[cfg(all(target_env="gnu",target_arch="x86_64"))]
mod disk;

#[test]
fn recognized_raw_invocation_orders_policy_and_panic_then_passes_only_exact_path() {
    const IMAGE:&str="D:\\Abcent-CAV2-Lab-0f65b09f1052de22c97abb239f98143d\\abcent-cav2-probe.exe";
    let args=[format!("\x22{IMAGE}\x22 --scratch-cav2-once"),format!("{IMAGE} --scratch-cav2-once")];
    for invocation in args {
        let called=RefCell::new(Vec::new());
        assert_eq!(enter(invocation.as_bytes(),||{called.borrow_mut().push(1);true},
            ||called.borrow_mut().push(2),|path|{assert_eq!(path,IMAGE);called.borrow_mut().push(3);67}),67);
        assert_eq!(called.into_inner(),vec![1,2,3]);
        assert_eq!(enter(invocation.as_bytes(),||false,||panic!("hook"),|_|panic!("IO")),71);
    }
}
#[test]
fn malformed_or_adversarial_raw_invocation_neither_configures_nor_runs() {
    const IMAGE:&str="D:\\Abcent-CAV2-Lab-0f65b09f1052de22c97abb239f98143d\\abcent-cav2-probe.exe";
    for args in [String::new(), IMAGE.to_string(), format!("{IMAGE} --SCRATCH-CAV2-ONCE"),
        format!("\x22{IMAGE} --scratch-cav2-once"),format!("{IMAGE}\x22 --scratch-cav2-once"),
        format!("{IMAGE} --scratch-cav2-once --other"),format!("{IMAGE} --scratch-cav2-once \x22\x22"),
        format!("{IMAGE} --scratch-cav2-once "),format!("{IMAGE}\t--scratch-cav2-once"),
        format!("{IMAGE}  --scratch-cav2-once"),format!("{IMAGE}\0 --scratch-cav2-once"),
        format!("{} --scratch-cav2-once", IMAGE.replace("D:","C:")), format!("--scratch-cav2-once {IMAGE}")]{
        assert_eq!(enter(args.as_bytes(),||panic!("policy"),||panic!("hook"),|_|panic!("IO")),64,"{args:?}");
    }
    assert_eq!(enter(&[0xff;160],||panic!("policy"),||panic!("hook"),|_|panic!("IO")),64);
}
