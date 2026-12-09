#!/usr/bin/env python3
"""Random differential-test case generator (usage: <seed> <count> <out.json> [kinds]). See ../make_fuzz_fixtures.py."""
import json, random, sys, os
seed=int(sys.argv[1]); n=int(sys.argv[2]); out=sys.argv[3]
R=random.Random(seed)
TAGS=['table','tr','td','th','tbody','thead','caption','colgroup','col','select','option','optgroup','template','frameset','frame','b','i','a','p','div','li','dd','dt','button','form','svg','math','foreignObject','mi','mo','annotation-xml','desc','title','font','nobr','s','u','em','body','html','head','noscript','hr','input','textarea','plaintext','table','b','a','p','td','tr','select','template','svg','math','font','i','em','s','address','h1','pre','listing','image','img','keygen','marquee','object','applet','ruby','rt','rp','rb','rtc','li','dl','button','base','link','meta','style','script','noframes','iframe','noembed','xmp','math','mtext','mglyph','malignmark','center','search','menu','dialog','br','wbr','embed','area','source','param','track','div','p','span','b','i','a','li','ul','ol','table','tr','td','th','tbody','caption','colgroup','col','form','button','select','option','optgroup',
 'textarea','script','style','title','svg','math','mi','path','foreignObject','desc','template','pre','h1','h2','img','br','input','hr','em','strong',
 'font','nobr','dl','dt','dd','body','html','head','frameset','iframe','xmp','noscript','label','section','figure','figcaption','code','u','s',
 'small','big','tt','address','object','applet','marquee','area','embed','wbr','keygen','param','source','track','rb','rt','rp','ruby','search',
 'menu','details','summary','dialog','main','nav','aside','center','listing','plaintext','image','noembed','noframes','annotation-xml','mtext','frame']
ATTRS=['class','id','href','style','data-x','data-wp-bind--x','title','alt','CLASS','Id','src','type','value','disabled','x:y','xlink:href','definitionURL','viewBox','encoding']
VALS=['a','a b','  A  b\tc ','x&amp;y','&lt;b&gt;','"q"',"it's",'','&copy','&#x41;','a\x00b','&notit;','text/html','application/xhtml+xml','javascript:alert(1)','b a  a']
TEXT=['x','hello',' ','\n','&amp;','&lt;','a&b','&#0;','\x00','\r\n','&nbsp;','<','>','&']
def attr():
    a=R.choice(ATTRS); q=R.choice(['"',"'",'',None])
    if q is None: return a
    v=R.choice(VALS)
    if q=='':
        v=v.replace(' ','').replace('"','').replace("'",'') or 'v'
    return f'{a}={q}{v}{q}'
def tok():
    r=R.random()
    if r<0.45:
        t=R.choice(TAGS)
        if R.random()<0.3: t=t.upper()
        at=' '.join(attr() for _ in range(R.randint(0,3)))
        return f'<{t}{" "+at if at else ""}{R.choice(["","","","/"," /"])}>'
    if r<0.7:
        return f'</{R.choice(TAGS)}>'
    if r<0.9: return R.choice(TEXT)
    return R.choice(['<!-- c -->','<!---->','<!DOCTYPE html>','<![CDATA[x]]>','<?pi x?>','</3>','<!x>','<!-->','</ >'])
def html(k):
    return ''.join(tok() for _ in range(R.randint(1,k*3)))
def ops(kind):
    o=[]
    for _ in range(R.randint(1,8)):
        r=R.random()
        if r<0.25: o.append(['next_tag', R.choice([None,R.choice(TAGS), {'class_name':'a'}, {'tag_name':R.choice(TAGS),'tag_closers':'visit'}])])
        elif r<0.4: o.append(['next_token'])
        elif r<0.5: o.append(['set_attribute', R.choice(ATTRS+['data-new','class']), R.choice(VALS+[True,False])])
        elif r<0.58: o.append(['add_class', R.choice(['a','b','new','A','c d'])])
        elif r<0.65: o.append(['remove_class', R.choice(['a','b','A','new'])])
        elif r<0.7: o.append(['remove_attribute', R.choice(ATTRS)])
        elif r<0.75: o.append(['set_modifiable_text', R.choice(['new','</script>','<b>&amp;','\nx','</textarea>','--> x','<!--',''])])
        elif r<0.8: o.append(['set_bookmark', R.choice(['m','n'])])
        elif r<0.85: o.append(['seek', R.choice(['m','n'])])
        elif r<0.9: o.append(['token'])
        elif r<0.93: o.append(['get_updated_html'])
        else: o.append(['class_list'])
    if R.random()<0.5: o.append(['dump'])
    return o
cases=[]
kinds=sys.argv[4].split(',')
for i in range(n):
    kind=R.choice(kinds)
    h=html(14)
    if kind=='normalize': cases.append({'kind':kind,'html':h,'ops':[]})
    elif kind=='dumponly': cases.append({'kind':R.choice(['fragment','full']),'html':h,'ops':[['dump']]})
    else: cases.append({'kind':kind,'html':h,'ops':ops(kind)})
json.dump(cases,open(out,'w'))
