import pathlib, subprocess, sys, tempfile
s=pathlib.Path(sys.argv[1]).read_text()
with tempfile.TemporaryDirectory() as dir:
 p=pathlib.Path(dir)
 start=s.find("fn completed_fence_value(raw:")
 if start<0:
  # The exact old compare treats MAX as greater than any ordinary target.
  a=s.index("unsafe { self.copy_fence.GetCompletedValue() } >= value")
  comparison=s[a:s.index(" >= value",a)+len(" >= value")].replace("unsafe { self.copy_fence.GetCompletedValue() }","raw")
  code="fn completed_fence_value(raw:u64)->Option<u64> { let value=7; if "+comparison+" {Some(raw)}else{None} }"
 else:
  code=s[start:s.index("\n/// ",start)]
 code+="""
 #[test] fn removed_is_not_completion() { assert_eq!(completed_fence_value(u64::MAX),None); }
 #[test] fn ordinary_fences_remain_numeric() {
   for raw in [0,6,7,8,u64::MAX-1] {assert_eq!(completed_fence_value(raw),Some(raw));}
 }
 """
 if start>=0:
  code+="""
  #[test] fn max_target_is_reserved_and_overflow_impossible() {
    assert_eq!(next_order_fence_value(0),Some(1));
    assert_eq!(next_order_fence_value(u64::MAX-2),Some(u64::MAX-1));
    assert_eq!(next_order_fence_value(u64::MAX-1),None);
    assert_eq!(next_order_fence_value(u64::MAX),None);
  }
  """
  assert s.count("GetCompletedValue()")>=12
  for anchor,needle in (("fn behind_copies(","drop(waited);"),("fn order(","drop(waited);"),("fn behind_fetch(","Err(()) => fail"),("fn send_lists(","if let Some(done)")):
   assert needle in s[s.index(anchor):].split("\n    fn ",1)[0]
 (p/"test.rs").write_text(code)
 subprocess.run([sys.argv[2],"--test","--edition=2024",p/"test.rs","-o",p/"test"],check=True)
 subprocess.run([p/"test",*(["--exact","removed_is_not_completion"] if start<0 else [])],check=True)
