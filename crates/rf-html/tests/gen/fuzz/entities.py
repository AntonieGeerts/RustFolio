#!/usr/bin/env python3
"""Random differential-test case generator (usage: <seed> <count> <out.json> [kinds]). See ../make_fuzz_fixtures.py."""
import json, random, sys, html.entities
R=random.Random(int(sys.argv[1])); n=int(sys.argv[2])
names=list(html.entities.html5.keys())
def ent():
    r=R.random()
    if r<0.5:
        nm=R.choice(names)
        if R.random()<0.3 and nm.endswith(';'): nm=nm[:-1]
        if R.random()<0.1: nm=nm[:R.randint(1,len(nm))]
        return '&'+nm
    if r<0.85:
        v=R.choice([0,9,10,13,0x41,0x80,0x81,0x8D,0x9F,0x9F+1,0xD800,0xDFFF,0xFFFE,0xFFFF,0x10FFFF,0x110000,0x1F600,R.randint(0,0x10FFFF),10**R.randint(1,12),0xFDD0,0x0B,0x7F,0x1FFFE])
        if R.random()<0.5: s='&#x'+R.choice(['%x','%X'])%v
        else: s='&#%d'%v
        if R.random()<0.3: s=s.replace('&#','&#000' if 'x' not in s else '&#',1).replace('&#x','&#x000',1)
        return s+R.choice([';',';','',' '])
    return R.choice(['&','&#','&#x','&#;','&#x;','&;','&&','&#xg;','&a','&amp','&AMP;'])
def chunk():
    return ''.join(R.choice([ent(),ent(),R.choice(['a','=','1',';',' ','x','Z'])]) for _ in range(R.randint(1,6)))
cases=[]
for i in range(n):
    a=chunk().replace('"','&quot;'); t=chunk().replace('<','&lt;')
    cases.append({'kind':'tag','html':f'<p title="{a}" data-x={a.replace(" ","").replace(">","") or "v"}>{t}</p><textarea>{t}</textarea><title>{t}</title>','ops':[['dump']]})
json.dump(cases,open(sys.argv[3],'w'))
