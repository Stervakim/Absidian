//! Metadata-only admission for the opt-in loaded-texture path. No decoded candidate or bind authority.
//! SPDX-License-Identifier: GPL-3.0-or-later
use std::ffi::OsStr;

pub(super) fn requested(value: Option<&OsStr>) -> bool {
    value == Some(OsStr::new("1"))
}

pub(super) struct ShapeBits {
    pub(super) only_2d: bool,
    pub(super) one_slice: bool,
    pub(super) sample_count_one: bool,
    pub(super) read_only: bool,
    pub(super) bcn: bool,
    pub(super) consistent: bool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) mips: u16,
}

/// A possible BCn control, *not* NTC format, sampler, material or quality eligibility.
pub(super) fn plausible(s: &ShapeBits) -> bool {
    let edge = s.width.max(s.height);
    s.only_2d && s.one_slice && s.sample_count_one && s.read_only && s.bcn && s.consistent
        && (1..=16_384).contains(&s.width) && (1..=16_384).contains(&s.height)
        && (1..=32 - edge.leading_zeros()).contains(&u32::from(s.mips))
}

/// Copies only descriptive facts. No addresses, D3D interfaces, descriptor/DLL/cache paths,
/// transient bytes, or authorization can cross this CPU advisory interface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Source {
    pub(super) format: i32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) mips: u16,
}

#[derive(Clone, Copy)]
pub(super) enum OriginalPhase {
    Deferred,
    Incomplete,
    Complete(Source), // original inline upload pieces only, never terminal fence/sample
}

#[derive(Clone, Copy)]
pub(super) enum Input {
    MissingOriginal,
    Stale,
    NotApplicable,
    Original(OriginalPhase),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(super) enum Reason {
    MissingOriginal,
    Stale,
    NotApplicable,
    WaitingForOriginal,
    IncompleteOriginal,
    ProviderUnavailable,
    ProviderRejectedTexture,
    AwaitingRendererEvidence,
}
pub(super) const N_REASONS: usize = Reason::AwaitingRendererEvidence as usize + 1;

/// Deliberately only negative/pending states. A later real provider must be separately
/// compiled and approved alongside native custody; there is no registration or loader.
#[derive(Clone, Copy)]
#[allow(dead_code)] // Graph boundary, not a provider in the shipped variant.
pub(super) enum CandidateState { LocalRejected, Pending }

pub(super) trait CandidateSource {
    fn consider(&self, source: Source) -> CandidateState;
}

pub(super) struct Gate<'a> {
    provider: Option<&'a dyn CandidateSource>,
}

pub(super) fn choose<'a>(on: bool, provider: impl FnOnce() -> Option<&'a dyn CandidateSource>) -> Option<Gate<'a>> {
    on.then(|| Gate { provider: provider() })
}

impl Gate<'_> {
    pub(super) fn classify(&self, input: Input) -> Reason {
        match input {
            Input::MissingOriginal => Reason::MissingOriginal,
            Input::Stale => Reason::Stale,
            Input::NotApplicable => Reason::NotApplicable,
            Input::Original(OriginalPhase::Deferred) => Reason::WaitingForOriginal,
            Input::Original(OriginalPhase::Incomplete) => Reason::IncompleteOriginal,
            Input::Original(OriginalPhase::Complete(source)) => match self.provider.map(|p| p.consider(source)) {
                None => Reason::ProviderUnavailable,
                Some(CandidateState::LocalRejected) => Reason::ProviderRejectedTexture,
                Some(CandidateState::Pending) => Reason::AwaitingRendererEvidence,
            },
        }
    }
}
