// SPDX-License-Identifier: GPL-3.0-or-later
//! Sanitized failure receipt for the private LF1024 test. Never a dispatch verdict.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ApiReport {
    code:u32, call:&'static str, target:&'static str,
    phase:&'static str,
    heap:Option<(i32,u32,u32)>,
}
impl ApiReport {
    pub(super) const fn new(code:i32,call:&'static str,target:&'static str)->Self {
        Self{code:code as u32,call,target,phase:"phase-unknown",heap:None}
    }
    pub(super) fn at(mut self,phase:&'static str)->Self {
        if self.phase=="phase-unknown" { self.phase=phase; }
        self
    }
    pub(super) fn target(mut self,target:&'static str)->Self { self.target=target;self }
    pub(super) fn heap(mut self,tier:i32,public:u32,physical:u32)->Self {
        if matches!(tier,1..=3) && public.checked_add(1)==Some(physical) {
            self.heap=Some((tier,public,physical));
        }
        self
    }
    #[cfg(any(test,feature="v8-ntc-lf1024-engineering"))]
    pub(super) fn json_fields(self)->String {
        let progress=match self.phase {
            "tail-seed-read"=>"after-seed-fence-before-sample-submit",
            "original-read"|"generic-read"|"bc4-read"|"tail-sample-read"|"paired-read"=>"after-phase-fence",
            "original-record"|"generic-record"|"bc4-record"|"tail-record"|"paired-record"=>"before-phase-submit",
            _=>"unknown",
        };
        let heap=self.heap.map_or_else(String::new,|(tier,public,physical)|format!(
            ",\"binding_tier\":{},\"legacy_public_descriptors\":{},\"tail_requested_descriptors\":{}",tier,public,physical));
        format!(",\"api_phase\":\"{}\",\"api_call\":\"{}\",\"api_target\":\"{}\",\"hresult\":\"0x{:08x}\",\"phase_progress\":\"{}\"{}",
            self.phase,self.call,self.target,self.code,progress,heap)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn exact_hresult_and_phase() {
        let e=ApiReport::new(0x80070057u32 as i32,"CreateComputePipelineState","generic-pso")
            .at("generic-record").at("tail-sample-read");
        let o=e.json_fields();
        assert_eq!(o,",\"api_phase\":\"generic-record\",\"api_call\":\"CreateComputePipelineState\",\"api_target\":\"generic-pso\",\"hresult\":\"0x80070057\",\"phase_progress\":\"before-phase-submit\"");
    }
    #[test] fn unknown_does_not_invent_error_or_dispatch() {
        let o=ApiReport::new(-1,"unclassified","unclassified").json_fields();
        assert!(o.contains("phase-unknown")&&o.contains("0xffffffff")
            &&!o.contains("error_message")&&!o.contains("gpu_dispatched"));
    }
    #[test] fn known_tail_post_seed_distinct_from_sample() {
        let e=ApiReport::new(-1,"Map","readback").target("tail-readback");
        assert!(e.at("tail-seed-read").json_fields().contains("after-seed-fence-before-sample-submit"));
        assert!(e.at("tail-sample-read").json_fields().contains("after-phase-fence"));
    }
    #[test] fn deterministic_only_exact_tail_geometry() {
        let e=ApiReport::new(-1,"CreateDescriptorHeap","tail-private-p-plus-one");
        assert!(e.heap(3,2_097_152,2_097_153).json_fields().contains("\"binding_tier\":3,\"legacy_public_descriptors\":2097152,\"tail_requested_descriptors\":2097153"));
        for (t,p,n) in [(0,2,3),(4,2,3),(2,3,3),(2,u32::MAX,0)] {assert!(!e.heap(t,p,n).json_fields().contains("binding_tier"));}
    }
}
