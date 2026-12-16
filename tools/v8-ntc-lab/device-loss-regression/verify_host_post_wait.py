"""Static placement and native pure-logic regressions for Host post-wait guards."""
import argparse,pathlib,re,subprocess,tempfile
p=argparse.ArgumentParser()
p.add_argument("host",type=pathlib.Path)
p.add_argument("rustc")
a=p.parse_args()
s=a.host.read_text()
def region(start,end):
 i=s.index(start)
 return s[i:s.index(end,i)]
def ordered(text,*anchors):
 i=-1
 for x in anchors:
  j=text.find(x,i+1)
  assert j>i, f"unsafe or missing ordering at {x}"
  i=j
ordered(region("pub(crate) fn read_now(","fn relay_card_back("),
 "crate::residency::execute(graphics", "issued = true;", "graphics.Signal",
 "wait_card(event, \"a mip level read back\")",
 "check_fence_after_wake(fence, sent)?", "if issued {", "std::mem::forget(", "fail(format_args!", "buffer.Map(")
ordered(region("fn relay_card_back(","fn relay_card_inflight("),
 "crate::residency::execute(graphics, &lists)", "graphics.Signal(&fence, sent)?",
 "wait_card(event, \"card copies fetched\")", "check_fence_after_wake(&fence, sent)?",
 "Ok(after)", "let after = match ran", "Err(e) => fail(")
ordered(region("let ((mut submitted","impl Drop for HostList") if "let ((mut submitted" in s else region("let groups = [&lists[..]];","impl Drop for HostList"),
 "a synchronous submission", "check_fence_after_wake(&self.fences[crate::queues::GRAPHICS], value)", "FINISHED.store(this_submission")
ordered(region("let signalled = crate::submitzones::host", "let mut closed: Vec<Closed>"),
 "self.send_groups(&mut submitted, queue, &lists, &ends)", "match signalled",
 "Err(e) => fail", "cut_executed.fire()", "lists.clear()", "prelude.finish(self)")
i=s.index("#[derive(Debug, PartialEq, Eq)]\nenum HostFenceProof")
end=s.index("\nfn check_fence_after_wake(",i)
code=s[i:end]+r'''
#[test]
fn rejects_device_removed_even_if_value_compares_greater() {
    assert_eq!(prove_host_fence(u64::MAX, 7), Err(HostFenceProof::DeviceRemoved));
}
#[test]
fn rejects_event_without_actual_completion_or_reserved_target() {
    assert_eq!(prove_host_fence(6,7), Err(HostFenceProof::Incomplete));
    assert_eq!(prove_host_fence(7,u64::MAX), Err(HostFenceProof::InvalidTarget));
}
#[test]
fn accepts_same_fence_target_or_later_values_only() {
    assert_eq!(prove_host_fence(7,7), Ok(()));
    assert_eq!(prove_host_fence(8,7), Ok(()));
}
'''
if "fn coverage_fence_fact(" in code:
 code+=r'''
#[test]
fn advisory_fence_observation_requires_a_nonzero_real_completion() {
    assert!(!coverage_fence_fact(0, 0));
    assert!(!coverage_fence_fact(42, 0));
    assert!(!coverage_fence_fact(6, 7));
    assert!(!coverage_fence_fact(u64::MAX, 7));
    assert!(!coverage_fence_fact(u64::MAX, u64::MAX));
    assert!(!coverage_fence_fact(7, u64::MAX));
    assert!(coverage_fence_fact(7, 7));
    assert!(coverage_fence_fact(8, 7));
}
'''

with tempfile.TemporaryDirectory() as d:
 d=pathlib.Path(d)
 f=d/"fence.rs";f.write_text(code)
 subprocess.run([a.rustc,"--edition=2024","-D","warnings","--test",f,"-o",d/"test"],check=True)
 subprocess.run([d/"test"],check=True)
