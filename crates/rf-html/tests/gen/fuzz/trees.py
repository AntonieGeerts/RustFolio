#!/usr/bin/env python3
"""Random differential-test case generator (usage: <seed> <count> <out.json> [kinds]). See ../make_fuzz_fixtures.py."""
import json, random, sys
R=random.Random(int(sys.argv[1])); n=int(sys.argv[2])
BLOCK=['div','p','section','ul','ol','li','dl','dt','dd','blockquote','figure','figcaption','h2','pre','form','button','details','summary','nav','main','table','select','template','svg','math','center','address','fieldset','label']
INL=['a','b','i','em','strong','span','code','u','s','small','font','nobr','big','tt','sub','sup','mark']
VOID=['br','img','input','hr','wbr','embed','source','area','meta','link','col']
TEXTS=['x','Hello world',' ','\n  ','a &amp; b','&lt;tag&gt;','&nbsp;','café','☃']
def attrs():
    out=[]
    for _ in range(R.randint(0,2)):
        out.append(R.choice(['class="a b"','id="x"','href="/p?a=1&amp;b=2"','data-wp-x="y"','style="color:red"','hidden','title=\'q "x"\'']))
    return (' '+' '.join(out)) if out else ''
def table(d):
    s='<table'+attrs()+'>'
    if R.random()<0.3: s+='<caption>cap</caption>'
    if R.random()<0.3: s+='<colgroup><col><col></colgroup>'
    for sec in R.sample(['thead','tbody','tfoot',None],R.randint(1,2)):
        if sec: s+=f'<{sec}>'
        for _ in range(R.randint(1,3)):
            s+='<tr>'
            for _ in range(R.randint(1,3)):
                c=R.choice(['td','th'])
                s+=f'<{c}>'+node(d+1)+(f'</{c}>' if R.random()<0.7 else '')
            s+='</tr>' if R.random()<0.7 else ''
        if sec and R.random()<0.7: s+=f'</{sec}>'
    return s+'</table>'
def node(d):
    if d>5: return R.choice(TEXTS)
    out=''
    for _ in range(R.randint(1,4)):
        r=R.random()
        if r<0.25: out+=R.choice(TEXTS)
        elif r<0.35: out+='<'+R.choice(VOID)+attrs()+R.choice(['','/'])+'>'
        elif r<0.38: out+=R.choice(['<!-- note -->','<!--x-->','<?pi d?>'])
        elif r<0.45: out+=table(d)
        elif r<0.5:
            out+='<select><option>a'+R.choice(['</option>',''])+'<optgroup label=g><option selected>b</optgroup><hr></select>'
        elif r<0.55:
            out+=R.choice(['<svg viewBox="0 0 1 1"><path d="M0"/><foreignObject><p>x</p></foreignObject><desc><b>d</b></desc><title>t</title></svg>','<math><mi>x</mi><mo>+</mo><annotation-xml encoding="text/html"><div>h</div></annotation-xml><mtext><b>t</b></mtext></math>'])
        elif r<0.75:
            t=R.choice(INL); out+=f'<{t}{attrs()}>'+node(d+1)+(f'</{t}>' if R.random()<0.85 else '')
        else:
            t=R.choice(BLOCK)
            if t in('table',): out+=table(d); continue
            if t in('select','svg','math'): continue
            out+=f'<{t}{attrs()}>'+node(d+1)+(f'</{t}>' if R.random()<0.85 else '')
    if R.random()<0.08: out+=R.choice(['</b>','</p>','</div>','</a>','</li>','</table>','</td>'])
    return out
OPS=[['dump']]
cases=[]
for i in range(n):
    h=node(0)
    k=R.choice(['fragment','full','normalize','fragment'])
    if k=='full' and R.random()<0.5: h='<!DOCTYPE html><html lang=en><head><title>T</title><meta charset=utf-8><style>p{}</style></head><body>'+h+'</body></html>'
    if k=='normalize': cases.append({'kind':k,'html':h,'ops':[]})
    else:
        ops=[['dump']] if R.random()<0.6 else [['next_tag',{'breadcrumbs':R.choice([['a'],['li'],['td','*'],['ul','li'],['*','b']])}],['token'],['set_bookmark','m'],['next_tag',None],['next_tag',None],['add_class','z'],['seek','m'],['token'],['set_attribute','data-q','1'],['serialize'],['dump']]
        cases.append({'kind':k,'html':h,'ops':ops})
json.dump(cases,open(sys.argv[3],'w'))
