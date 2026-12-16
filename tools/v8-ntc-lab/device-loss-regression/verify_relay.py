"""Compile the actual host relay landing decision, not a reimplemented model."""
import argparse
import pathlib
import subprocess
import tempfile

p = argparse.ArgumentParser()
p.add_argument("host", type=pathlib.Path)
p.add_argument("rustc")
a = p.parse_args()
src = a.host.read_text()
start = src.index("fn landable(")
enum = src.rfind("#[derive(Debug, PartialEq, Eq)]\nenum RelayFenceError", 0, start)
if enum >= 0:
    start = enum
end = src.index("\n/// For one plan of copies", start)
tests = r'''
#[test]
fn rejects_device_removal_in_either_queue_before_any_retirement() {
    let line = [None, Some((0, 7)), None, Some((1, 4))];
    for status in [[u64::MAX, 4], [7, u64::MAX], [u64::MAX, u64::MAX]] {
        assert_eq!(format!("{:?}", landable(&line, status)), "Err(DeviceRemoved)");
    }
}
#[test]
fn rejects_reserved_target_and_invalid_queue() {
    assert_eq!(format!("{:?}", landable(&[Some((0,u64::MAX))], [7, 4])), "Err(InvalidFlightFence)");
    assert_eq!(format!("{:?}", landable(&[Some((2,1))], [7, 4])), "Err(InvalidFlightFence)");
}
#[test]
fn healthy_queues_keep_prefix_order() {
    let line = [None, Some((0, 7)), None, Some((1, 4)), None];
    assert_eq!(format!("{:?}", landable(&line, [6, 4])), "Ok(1)");
    assert_eq!(format!("{:?}", landable(&line, [7, 3])), "Ok(3)");
    assert_eq!(format!("{:?}", landable(&line, [7, 4])), "Ok(5)");
    assert_eq!(format!("{:?}", landable(&[], [0, 0])), "Ok(0)");
}
'''
with tempfile.TemporaryDirectory() as d:
    pth = pathlib.Path(d)
    f = pth / "relay.rs"
    f.write_text(src[start:end] + tests)
    subprocess.run([a.rustc, "--edition=2024", "-D", "warnings", "--test", f, "-o", pth / "test"], check=True)
    subprocess.run([pth / "test", "--test-threads=1", "--exact", "rejects_device_removal_in_either_queue_before_any_retirement"],check=True) if "enum RelayFenceError" not in src else subprocess.run([pth / "test"],check=True)
