"""Compile the exact pure FG/NR decisions and verify source order on the NR caller."""
import pathlib
import subprocess
import sys
import tempfile

root = pathlib.Path(sys.argv[1])
rustc = sys.argv[2]
fg = (root / "dlssfg.rs").read_text()
i = fg.index("#[derive(Debug, PartialEq, Eq)]\nenum FgFenceStatus")
fg_tests = fg[i:fg.index("\nimpl Presenting {", i)]
nr = (root / "dlss/nr.rs").read_text()
i = nr.index("fn reap_completed<T>")
test = nr.index("    #[test]\n    fn removed_device_never_retires_work_or_returns_a_reusable_fence")
nr_tests = nr[i:nr.index("\nimpl State", i)] + nr[test:nr.index("\n    #[test]", test + 6)]
i = nr.index("fn run(&mut self, host: &Host")
submit = nr[i:nr.index("\n}\n", i)]
assert submit.index("next_order_fence_value(self.sent)") < submit.index("allocator.Reset()")
assert submit.index("run_own_over_picture(&own.list, &self.fence, next)") < submit.index("self.sent = next")
with tempfile.TemporaryDirectory() as d:
    p = pathlib.Path(d)
    for name, src in (("fg", fg_tests), ("nr", nr_tests)):
        f = p / (name + ".rs")
        f.write_text(src)
        subprocess.run([rustc, "--edition=2024", "-D", "warnings", "--test", f, "-o", p / name], check=True)
        subprocess.run([p / name], check=True)
