#!/usr/bin/env python3
"""Random differential-test case generator (usage: <seed> <count> <out.json> [kinds]). See ../make_fuzz_fixtures.py."""
import json, random, sys
R=random.Random(int(sys.argv[1])); n=int(sys.argv[2])
STATE={'myPlugin':{'open':True,'closed':False,'text':'Hi <b>&amp;</b> "q" \'s\'','num':42,'neg':-3,'float':1.5,'big':1e20,'small':0.00001,'whole':2.0,'zero':0,'empty':'','str0':'0',
  'list':['a','b','c'],'nums':[1,2.5,-1],'obj':{'a':1,'nested':{'deep':'yes'},'0':'zero'},'nullv':None,'cls':'is-active','color':'red','url':'https://x.y/?a=1&b=<2>',
  'items':[{'id':1,'name':'One'},{'id':2,'name':'Two & <three>'}],'emptylist':[],'emptyobj':{},'uni':'café    ','spaces':'  a  ','style':'color: blue; x'},
  'other':{'text':'Other!','open':False,'list':['o1']}}
REFS=['state.open','state.closed','!state.open','!state.closed','state.text','state.num','state.neg','state.float','state.big','state.small','state.whole','state.zero','state.empty','state.str0',
 'state.list','state.list.length','state.list.0','state.list.5','state.text.length','state.obj','state.obj.a','state.obj.nested.deep','state.obj.0','state.obj.length','state.nullv','state.missing',
 'state.missing.deep','!state.missing','!state.list','!state.emptylist','state.emptylist','state.emptyobj','state.cls','state.color','state.url','state.items.1.name','state.nums.1','state.uni','state.spaces',
 'other::state.text','other::state.open','context.c','context.n.x','context.list','context.list.length','!context.c','context.item','context.item.name','context.missing','state','context','state.style',
 '','!','state.','.state','myPlugin::state.text','::state.text','unknown::state.text','state.derivedA','state.derivedB','!state.derivedB','state.derivedC.x']
CTX=['{"c":"C1","n":{"x":"X"},"list":[1,2]}','{"c":false}','{"c":0,"list":[]}','other::{"c":"oc"}','{"c":"<b>"}','not json','{"item":{"name":"N"}}','[]','{"c":null}','"str"','{"c":1.0,"n":{"x":2}}']
DIRS=['bind--hidden','bind--aria-expanded','bind--data-x','bind--href','bind--value','bind--title','bind--id','bind--onclick','bind--class','bind--style','bind--checked','bind--data-wp-x',
 'class--active','class--is-open','class--a---1','class--Foo','class--x---y','style--color','style--background-color','style--width','text','text--x','each','each--it','each-child','context','context---u',
 'interactive','router-region','on--click','watch','init','bind','class','style','key','run','bind--aria-x---u','bind--x---u']
TAGS=['div','span','p','a','button','ul','li','section','img','input','br','object','textarea','title','script','style','svg','math','template','h2','figure','nav','label']
def attrs(depth):
    out=[]
    for _ in range(R.randint(0,3)):
        d=R.choice(DIRS)
        if d=='interactive': v=R.choice(['myPlugin','other','','{"namespace":"other"}','{"x":1}','my-plugin/x',None])
        elif d.startswith('context'): v=R.choice(CTX)
        elif d=='router-region': v=R.choice(['r1','{"id":"r2","attachTo":"body"}',''])
        else: v=R.choice(REFS)
        if v is None: out.append('data-wp-'+d)
        else: out.append("data-wp-%s='%s'"%(d,v.replace("'",'&#39;')))
    for _ in range(R.randint(0,2)):
        out.append(R.choice(['class="foo active"','class="a---1 x"','style="color:green;margin:0"','style=""','hidden','title="t"','id="el1"','aria-expanded="true"','value="v"','class']))
    return (' '+' '.join(out)) if out else ''
def node(d):
    s=''
    for _ in range(R.randint(1,3)):
        r=R.random()
        if r<0.25 or d>4: s+=R.choice(['txt','a &amp; b','<b>bold</b>',' ','<!-- c -->'])
        else:
            t=R.choice(TAGS)
            if t in ('img','input','br'): s+=f'<{t}{attrs(d)}>'; continue
            if t=='template':
                s+=f'<template{attrs(d)}>'+node(d+1)+'</template>'; continue
            s+=f'<{t}{attrs(d)}>'+(node(d+1) if t not in('textarea','title','script','style') else 'raw')+(f'</{t}>' if R.random()<0.97 else '')
    return s
cases=[]
for i in range(n):
    h=f'<div data-wp-interactive="{R.choice(["myPlugin","myPlugin","other"])}"' + (" data-wp-context='%s'"%R.choice(CTX) if R.random()<0.5 else '') + '>' + node(0) + '</div>'
    der=[]
    if R.random()<0.4:
        der=[{'ns':'myPlugin','path':'derivedA','returns':R.choice(['DA',3,True,False,None,['x'],{'k':'v'},1.5])},{'ns':'myPlugin','path':'derivedB','context_key':'c'},{'ns':'myPlugin','path':'derivedC.x','state_key':'color'}]
    cases.append({'html':h,'state':STATE,'config':{'myPlugin':{'k':1}} if R.random()<0.3 else {},'derived':der})
json.dump(cases,open(sys.argv[3],'w'))
