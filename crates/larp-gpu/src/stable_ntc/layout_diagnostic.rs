// SPDX-License-Identifier: GPL-3.0-or-later
//! Static failure fields and monotonic progress from actually observed fences.
//! No pointers, resources, paths, input bytes, OS strings, or dispatch inference.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct LayoutIssue {
    phase:&'static str,
    site:&'static str,
}
impl LayoutIssue {
    pub(super) const fn new(site:&'static str)->Self {Self{phase:"phase-unknown",site}}
    pub(super) fn at(mut self,phase:&'static str)->Self {
        if self.phase=="phase-unknown" {self.phase=phase;}
        self
    }
    #[cfg(any(test,feature="v8-ntc-lf1024-engineering"))]
    pub(super) fn json_fields(self,passed:Progress)->String {
        format!(",\"layout_phase\":\"{}\",\"layout_check\":\"{}\",\"observed_proof_through\":\"{}\"",
            self.phase,self.site,passed.label())
    }
}
/// Ordered observations for this exact private run, not authorization or
/// a declaration of 2/255 quality. Every promotion occurs after its separate
/// same-owner/fence evidence and the existing custody checkpoint.
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub(super) enum Progress {#[default] None, FencedOriginal, GenericReadback, TypedBc4}
impl Progress {
    pub(super) fn original(&mut self) {
        if *self==Self::None {*self=Self::FencedOriginal;}
    }
    pub(super) fn generic(&mut self) {
        if *self==Self::FencedOriginal {*self=Self::GenericReadback;}
    }
    pub(super) fn typed_bc4(&mut self) {
        if *self==Self::GenericReadback {*self=Self::TypedBc4;}
    }
    #[cfg(any(test,feature="v8-ntc-lf1024-engineering"))]
    fn label(self)->&'static str {
        match self {Self::None=>"none",Self::FencedOriginal=>"original-fenced-byte-copy",
            Self::GenericReadback=>"generic-validated-readback",Self::TypedBc4=>"typed-bc4-ready"}
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn exact_phase_site_and_previous_proof() {
        let mut p=Progress::default();p.original();p.generic();p.typed_bc4();
        let e=LayoutIssue::new("pair-actual-count").at("tail-record").at("tail-sample-read");
        assert_eq!(e.json_fields(p),",\"layout_phase\":\"tail-record\",\"layout_check\":\"pair-actual-count\",\"observed_proof_through\":\"typed-bc4-ready\"");
    }
    #[test] fn cannot_promote_unobserved_or_out_of_order_stages() {
        let mut p=Progress::default();p.typed_bc4();p.generic();assert_eq!(p,Progress::None);
        p.original();p.typed_bc4();assert_eq!(p,Progress::FencedOriginal);
        p.generic();p.original();assert_eq!(p,Progress::GenericReadback);
        p.typed_bc4();p.generic();assert_eq!(p,Progress::TypedBc4);
    }
    #[test] fn layout_does_not_invent_api_quality_or_submission() {
        let json=LayoutIssue::new("unclassified").json_fields(Progress::None);
        for unknown in ["hresult","quality","submitted","gpu_dispatched"] {assert!(!json.contains(unknown));}
        assert!(json.contains("phase-unknown")&&json.contains("\"observed_proof_through\":\"none\""));
    }
}
