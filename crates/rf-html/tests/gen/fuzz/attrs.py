#!/usr/bin/env python3
"""Random differential-test case generator (usage: <seed> <count> <out.json> [kinds]). See ../make_fuzz_fixtures.py."""
import json, random, sys
R=random.Random(int(sys.argv[1])); n=int(sys.argv[2])
NAMES=['href','HREF','src','class','CLASS','id','data-x','title','action','cite','background','formaction','poster','srcset','style','a b','a=b','a>b','a"b',"a'b",'a/b','','﷐x','x\x00','é','data-é','aria-label','xlink:href','onclick','data','codebase','longdesc','usemap','profile','value','checked']
VALS=[True,False,'','x','a b','http://example.com/a?b=1&c=2','javascript:alert(1)','JaVaScRiPt:x','//evil.com','/rel/path','#frag','mailto:a@b.c','data:text/html,x','ftp://f','  http://x  ','http://x/é?q=a b','tel:123','<>"\'&','&amp;','&#x41;','a\x00b','\n\t','x'*3,'https://a.b/?a[]=1','irc://x','sms:1','fax:1','http://xn--a.b','HTTP://UP','http://[::1]:80/','%20 %0a','foo:bar','?q','./a:b','a:b/c']
CLS=['a','b','A','a b','','  ','x-y','é','a&b','&amp;','c\td','b','a']
HTML=['<a>','<a href="x">','<div class="a b A">','<p class="&amp; a&lt;b">','<img src=x alt>','<div a=1 A=2 a=3 class=a CLASS=b>','<div/>','<input value="v" checked>','<form action="/x"><button formaction=y>','<object data="x" codebase=y>','<blockquote cite=x>','<div class="">','<div class>','<div class="  a   b  ">','<svg><a xlink:href="#x" href="y"></svg>','<script src=a.js>x</script>','<div\tclass\n=\n"a"\n>']
cases=[]
for i in range(n):
    ops=[['next_tag']]
    for _ in range(R.randint(1,8)):
        r=R.random()
        if r<0.45: ops.append(['set_attribute',R.choice(NAMES),R.choice(VALS)])
        elif r<0.6: ops.append(['remove_attribute',R.choice(NAMES)])
        elif r<0.72: ops.append(['add_class',R.choice(CLS)])
        elif r<0.82: ops.append(['remove_class',R.choice(CLS)])
        elif r<0.86: ops.append(['has_class',R.choice(CLS)])
        elif r<0.9: ops.append(['class_list'])
        elif r<0.94: ops.append(['get_attribute',R.choice(NAMES)])
        elif r<0.97: ops.append(['get_updated_html'])
        else: ops.append(['next_tag'])
    ops.append(['token'])
    cases.append({'kind':'tag','html':R.choice(HTML)+R.choice(['','<b class=a>t</b>']),'ops':ops})
json.dump(cases,open(sys.argv[3],'w'))
