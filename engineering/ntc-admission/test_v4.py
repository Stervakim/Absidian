import unittest
from dataclasses import replace
import test_v3
from health_v4 import HealthAuthority, decide_with_health, MAX
from core import Mode,Original
from gate import Attestation

class IncarnationTests(unittest.TestCase):
    def setUp(self):
        old=test_v3.HealthTests(); old.setUp()
        self.x=old.x; self.device=old.device; self.fence=old.native_fence
        self.a=HealthAuthority()
        self.a1=self.a.recreate(self.x.b.device,1,self.device,self.fence)
        self.assertTrue(self.a.confirm_original(self.a1,self.device,self.fence,self.x.o,25))
    def reuse(self):
        self.assertIsNotNone(self.a.recreate(self.x.b.device,2,object(),object()))
        i=self.a.recreate(self.x.b.device,3,self.device,self.fence)
        b=replace(self.x.b,epoch=3)
        o=Original(b,object())
        return i,o,replace(self.x.l,binding=b,original=o)
    def decide(self,i,l=None,r=None,lookup=lambda:None):
        return decide_with_health(l or self.x.l,r,self.x.issuer,lookup,self.a,i)
    def test_exact_v3_red_reproduction(self):
        from health import HealthAuthority as V3, decide_with_health as decide_v3
        a=V3(); self.assertTrue(a.recreate(self.x.b.device,1,self.device,self.fence))
        self.assertTrue(a.recreate(self.x.b.device,2,object(),object()))
        self.assertTrue(a.recreate(self.x.b.device,3,self.device,self.fence))
        b=replace(self.x.b,epoch=3); o=Original(b,object())
        l=replace(self.x.l,binding=b,original=o)
        self.assertTrue(a.confirm_original(self.device,self.fence,o,25))
        self.assertTrue(a.observe(self.device,self.fence,MAX)) # delayed epoch 1
        self.assertIs(decide_v3(l,None,None,None,a).route,Mode.NONE)
    def test_reused_handles_reject_replay_and_wrong_epoch(self):
        i,o,l=self.reuse()
        self.assertIsNot(i,self.a1)
        self.assertFalse(self.a.confirm_original(self.a1,self.device,self.fence,o,25))
        self.assertIs(self.decide(i,l).route,Mode.NONE)
        self.assertTrue(self.a.confirm_original(i,self.device,self.fence,o,25))
        self.assertFalse(self.a.observe(self.a1,self.device,self.fence,MAX))
        self.assertFalse(self.a.observe(replace(i,epoch=1),self.device,self.fence,MAX))
        self.assertFalse(self.a.observe(replace(i),self.device,self.fence,MAX))
        self.assertFalse(self.a.observe(i,self.device,object(),MAX))
        self.assertIs(self.decide(self.a1,l).route,Mode.NONE)
        self.assertIs(self.decide(i,l).original,o)
    def test_current_loss_sticky_even_with_healthy_bcn_control(self):
        l=replace(self.x.l,completed=MAX)
        self.assertIs(self.decide(self.a1,l,self.x.r).original,self.x.o)
        self.assertTrue(self.a.observe(self.a1,self.device,self.fence,MAX))
        self.assertFalse(self.a.confirm_original(self.a1,self.device,self.fence,self.x.o,25))
        self.assertIs(self.decide(self.a1,l).route,Mode.NONE)
        self.assertIsNone(self.a.recreate(self.x.b.device,1,object(),object()))
    def test_lookup_cannot_publish_after_incarnation_replacement(self):
        def lookup():
            self.a.recreate(self.x.b.device,2,object(),object())
            return Attestation(self.x.issuer,self.x.snapshot,self.x.f,self.x.r,self.x.g,True)
        self.assertIs(self.decide(self.a1,r=self.x.r,lookup=lookup).route,Mode.NONE)
