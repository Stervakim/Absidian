"""Compile the exact CardClock evidence checks, not the native GPU clock."""
import pathlib
import subprocess
import sys
import tempfile

s = pathlib.Path(sys.argv[1]).read_text()
a = s.index("fn clock_idle_proven(")
b = s.index("// Each worker exclusively uses its event.", a)
c = s.index("fn completed_fence_value(")
e = s.index("/// The clock's second thread", c)
with tempfile.TemporaryDirectory() as d:
    p = pathlib.Path(d)
    source = pathlib.Path(__file__).with_name("card_clock_regression.rs").read_bytes()
    (p / "clock-helpers.rs").write_text(s[a:b] + s[c:e])
    (p / "regression.rs").write_bytes(source)
    subprocess.run([sys.argv[2], "--edition=2024", "--test", "-D", "warnings", p / "regression.rs", "-o", p / "test"], check=True)
    subprocess.run([p / "test"], check=True)
