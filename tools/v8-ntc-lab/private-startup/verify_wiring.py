#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Static entrypoint-order checks. Does not run Abcent, Tauri, or a native SDK."""
from pathlib import Path
import sys

def verify(src):
    main,run,activation,policy,preflight, settings = src
    body=main.split("fn main() -> Result<()> {",1)[1]
    status=body.split("if let Command::AbcentNtcReadiness",1)[1]
    assert status.index("return Ok(())") < status.index("tune_allocator()")
    runbody=run.split("pub fn run(",1)[1]
    guard=runbody.index("status.require_game()")
    order=("crate::mods::start_ultrawide", "wait_for_previous()", "Config::load()",
           "std::fs::read(exe)", "cfg.cache_subdir(", "larp_loader::load(")
    assert all(guard<runbody.index(k) for k in order)
    assert "mods::start_ultrawide" not in body
    assert "play_allowed\\\":false" in policy
    assert "effective_ntc\\\":false" in policy
    assert "pub fn require_game(&self)->Result<(),Block> { Err(self.block()) }" in policy
    assert "prepare_stable_ntc_roughness(generation,sdk,link,input,mip)" in activation
    assert "sdk:&ReviewedRuntime" in activation and "input:&ReviewedInput" in activation
    assert "same_link(e.link,self.pass.source)" in activation
    assert "e.owner==self.pass.owner" in activation
    assert "e.ntex_identity==self.pass.ntex_hash && e.mip==self.pass.mip" in activation
    assert "ABCENT_NTC_PREFLIGHT_V1" in preflight
    for setting in ("LARP_RESOLUTION","LARP_UPSCALER","LARP_UPSCALER_SCALE","LARP_FRAME_GENERATOR","LARP_FRAME_GENERATION"):
        assert setting in settings and setting in policy

if __name__=="__main__":
    root=Path(sys.argv[1])
    paths=("apps/larp/src/main.rs","apps/larp/src/run.rs",
           "crates/larp-gpu/src/stable_ntc/startup.rs","crates/larp-gpu/src/stable_ntc/start_policy.rs",
           "crates/larp-gpu/src/mip_ntc_preflight.rs","crates/larp-game/src/settings.rs")
    src=[(root/p).read_text() for p in paths]
    verify(src)
    mutants=((1,"status.require_game()","Ok::<_,()> (())"),(2,"e.mip==self.pass.mip","true"),
             (3,r'play_allowed\":false',r'play_allowed\":true'),
             (0,"return Ok(())","return Err(anyhow::anyhow!(\"no read-only return\"))"))
    for i,old,new in mutants:
        altered=src.copy()
        assert old in altered[i]
        altered[i]=altered[i].replace(old,new,1)
        try:
            verify(altered)
        except (ValueError,IndexError,AssertionError):
            continue
        raise AssertionError("an unsafe entrypoint mutation escaped")
    print("Source wiring verified; four leaking/bypassing mutations rejected. No application launched.")
