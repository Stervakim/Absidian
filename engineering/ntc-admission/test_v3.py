from dataclasses import replace
import unittest
import test_v2
from core import *
from health import HealthAuthority, decide_with_health, MAX

class HealthTests(unittest.TestCase):
    def setUp(self):
        self.x=test_v2.Gate(); self.x.setUp()
        self.a=HealthAuthority()
        self.device=object(); self.native_fence=object()
        self.a.recreate(self.x.b.device,self.x.b.epoch,self.device,self.native_fence)
        self.a.confirm_original(self.device,self.native_fence,self.x.o,25)
    def decide(self,l=None,r=None,authority=None):
        return decide_with_health(l or self.x.l,r,self.x.issuer,lambda:None,
                                  authority or self.a)
    def test_exact_v2_repro_and_trusted_removal(self):
        from gate import decide_checked
        self.assertIs(decide_checked(replace(self.x.l,completed=MAX),None,None,None).route,Mode.BCN)
        self.assertTrue(self.a.observe(self.device,self.native_fence,MAX))
        for completed in (7,MAX):
            d=self.decide(replace(self.x.l,completed=completed))
            self.assertIs(d.route,Mode.NONE); self.assertIsNone(d.original)
        self.assertFalse(self.a.confirm_original(self.device,self.native_fence,self.x.o,25))
        self.assertIs(self.decide().route,Mode.NONE)
    def test_untrusted_candidate_sentinel_cannot_kill_healthy_original(self):
        d=self.decide(replace(self.x.l,completed=MAX),self.x.r)
        self.assertIs(d.route,Mode.BCN); self.assertIs(d.original,self.x.o)
        self.assertFalse(self.a.observe(self.device,object(),MAX))
        self.assertIs(self.decide().route,Mode.BCN)
    def test_recreate_needs_rebound_and_revalidation_old_reports_ignored(self):
        self.a.observe(self.device,self.native_fence,MAX)
        b=replace(self.x.b,epoch=self.x.b.epoch+1)
        o=Original(b,object())
        new=replace(self.x.l,binding=b,original=o,fence=object(),snapshot=object())
        device,fence=object(),object()
        self.assertTrue(self.a.recreate(b.device,b.epoch,device,fence))
        self.assertIs(self.decide(new).route,Mode.NONE)
        self.assertIs(self.decide().route,Mode.NONE)
        self.assertFalse(self.a.observe(self.device,self.native_fence,MAX))
        self.assertFalse(self.a.confirm_original(device,fence,self.x.o,25))
        self.assertIs(self.decide(new).route,Mode.NONE)
        self.assertTrue(self.a.confirm_original(device,fence,o,25))
        self.assertFalse(self.a.recreate(self.x.b.device,self.x.b.epoch,self.device,self.native_fence))
        self.assertIs(self.decide(new).original,o)
    def test_missing_expired_mismatch_or_direct_removal(self):
        self.assertIs(self.decide(authority=HealthAuthority()).route,Mode.NONE)
        self.assertIs(self.decide(replace(self.x.l,now=26)).route,Mode.NONE)
        self.assertIs(self.decide(replace(self.x.l,original=Original(self.x.b,object()))).route,Mode.NONE)
        self.assertTrue(self.a.observe(self.device,self.native_fence,None,removed=True))
        self.assertIs(self.decide().route,Mode.NONE)
    def test_healthy_authorized_candidate_can_pass(self):
        from gate import Attestation
        x=self.x
        evidence=Attestation(x.issuer,x.l.snapshot,x.f,x.r,x.g,True)
        self.assertIs(decide_with_health(x.l,x.r,x.issuer,lambda:evidence,self.a).route,Mode.FEEDBACK)
        self.a.observe(self.device,self.native_fence,MAX)
        self.assertIs(decide_with_health(x.l,x.r,x.issuer,lambda:evidence,self.a).route,Mode.NONE)
    def test_removal_during_candidate_lookup_is_rechecked(self):
        from gate import Attestation
        x=self.x
        def lookup():
            self.a.observe(self.device,self.native_fence,MAX)
            return Attestation(x.issuer,x.l.snapshot,x.f,x.r,x.g,True)
        out=decide_with_health(x.l,x.r,x.issuer,lookup,self.a)
        self.assertIs(out.route,Mode.NONE)
        self.assertIsNone(out.original)
if __name__=='__main__':unittest.main()
