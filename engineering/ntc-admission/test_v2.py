from dataclasses import replace
import unittest
from gate import *

class Gate(unittest.TestCase):
 def setUp(self):
    h='a'*64
    self.b=Binding(h,h,h,h,h,h,h,1,(('normal','BC5_UNORM'),),(0,2))
    self.o=Original(self.b,object())
    self.f=object()
    self.snapshot=object()
    self.t=Tile('normal',0,3,2)
    self.p=Policy(Mode.FEEDBACK,self.b,self.o,h,5,10,1000,(('main',1000),),(('normal','motion',5),))
    self.l=Live(self.b,self.o,self.f,7,25,120,True,True,False,(self.t,),self.snapshot,self.p)
    chain=(self.t,Tile('normal',1,1,1),Tile('normal',2,0,0))
    self.r=Receipt(self.p,h,self.f,7,20,30,33300,False,True,True,100,50,70,15,
                   (('main',900),),(('normal','motion',4),),
                   tuple(TileProof(t,self.snapshot,self.f,7) for t in chain))
    self.g=Manifest(self.b,(Role('normal','BC5_UNORM','RG','linear','tangent+Y/+Z'),),
                    ((4,4),(2,2),(1,1)),False,(self.t,))
    self.issuer=object()
 def verify(self,l,r,g):
    award=Attestation(self.issuer,l.snapshot,l.fence,r,g,True)
    return decide_checked(l,r,self.issuer,lambda: award)
 def test_explicit_trust_and_ready(self):
    self.assertIs(self.verify(self.l,self.r,self.g).route,Mode.FEEDBACK)
    self.assertIs(decide_checked(self.l,self.r,self.issuer,lambda:None).original,self.o)
    a=Attestation(object(),self.snapshot,self.f,self.r,self.g,True)
    self.assertIs(decide_checked(self.l,self.r,self.issuer,lambda:a).route,Mode.BCN)
 def test_receipt_fabrication(self):
    a=Attestation(self.issuer,self.snapshot,self.f,self.r,self.g,True)
    for r in [replace(self.r),replace(self.r,quality=(('normal','motion',0),))]:
        self.assertIs(decide_checked(self.l,r,self.issuer,lambda:a).route,Mode.BCN)
    self.assertIs(decide_checked(replace(self.l,snapshot=object()),self.r,self.issuer,lambda:a).route,Mode.BCN)
 def test_format_not_prefix_and_swizzle(self):
    for row in [Role('normal','BC5_BOGUS','RG','linear','tangent+Y/+Z'),
                Role('normal','BC5_UNORM','GR','linear','tangent+Y/+Z')]:
        self.assertIs(self.verify(self.l,self.r,replace(self.g,roles=(row,))).route,Mode.BCN)
    b=replace(self.b,formats=(('normal','BC5_BOGUS'),))
    self.assertIs(self.verify(replace(self.l,binding=b,original=Original(b,object())),self.r,self.g).route,Mode.NONE)
 def test_duplicates_and_manifest_halo(self):
    for f in [(self.t,self.t),(Tile('normal',0,65535,65535),), (Tile('normal',0,2,2),)]:
        self.assertIs(self.verify(replace(self.l,footprint=f),self.r,replace(self.g,required=(self.t,))).route,Mode.BCN)
    halo=Tile('normal',0,2,2)
    self.assertIs(self.verify(replace(self.l,footprint=(self.t,halo)),self.r,replace(self.g,required=(self.t,halo))).route,Mode.BCN)
    self.assertIs(self.verify(self.l,self.r,replace(self.g,packed=True)).route,Mode.BCN)
 def test_endorsed_out_of_bounds(self):
    tile=Tile('normal',0,65535,65535)
    self.assertIs(self.verify(replace(self.l,footprint=(tile,)),self.r,replace(self.g,required=(tile,))).route,Mode.BCN)
 def test_memory_and_frame_conditions(self):
    for kw in [{'peak_bytes':0},{'peak_bytes':49},{'base_p99_us':33301},{'fg':True},{'closed':False}]:
        self.assertIs(self.verify(self.l,replace(self.r,**kw),self.g).route,Mode.BCN)
 def test_original_stale(self):
    self.assertIs(self.verify(replace(self.l,binding=replace(self.b,epoch=2)),self.r,self.g).route,Mode.NONE)
 def test_sample_requires_real_scope(self):
    p=replace(self.p,mode=Mode.SAMPLE)
    r=replace(self.r,policy=p,tiles=())
    l=replace(self.l,approved_policy=p,footprint=())
    self.assertIs(self.verify(l,r,replace(self.g,required=())).route,Mode.SAMPLE)
    self.assertIs(self.verify(l,r,self.g).route,Mode.BCN)
if __name__=='__main__':unittest.main()
