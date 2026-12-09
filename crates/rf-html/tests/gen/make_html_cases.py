#!/usr/bin/env python3
"""Generates tests/fixtures/html_cases.json: op scripts for WP_HTML_Processor
(create_fragment / create_full_parser / normalize). Run tag_runner.php on it."""
import json, os
cases = []
def c(html, *ops, kind='fragment'):
    cases.append({'kind': kind, 'html': html, 'ops': [list(o) for o in ops]})

D = ('dump',)
docs = [
    '', 'plain text', '<p>Hello <b>world</b>!</p>', '<div><p>one<p>two</div>', '<ul><li>One<li>Two<li>Three</ul>',
    '<dl><dt>a<dd>b<dt>c</dl>', '<p>a<div>b</div>c</p>', '<p>x</p></p>', '</p>', '</div>stray', '<b><i>x</b>y</i>',
    '<a href="1">a<a href="2">b</a>', '<b>1<p>2</b>3</p>', '<h1>a<h2>b</h1>c', '<h1>a</h2>b',
    '<button>a<button>b</button>', '<form><form>x</form>', '<form><div></form>x</div>',
    '<img src=a><br><hr><input type=hidden><input>', '<image src=x>', '</br>', '<br/>', '<p/>x',
    '<table><tr><td>1</td><td>2</td></tr></table>', '<table><td>x</table>', '<table><caption>c</caption><colgroup><col></colgroup><tbody><tr><th>h</table>',
    '<table><col><tr><td>x</td></tr></table>', '<table> <tr> <td>a</td> </tr> </table>', '<table>text</table>', '<table><div>x</div></table>',
    '<table><input type=hidden></table>', '<table><input type=text></table>', '<table><form></table>',
    '<template><p>a</template>b', '<template><td>x</td></template>', '<template><tr><td>1</td></tr></template>',
    '<svg><circle r=1 /><g><path d="M0"/></g></svg>', '<svg viewBox="0 0 1 1"><foreignObject><p>x</p></foreignObject></svg>',
    '<svg><title>t</title><desc>d</desc></svg>', '<math><mi>x</mi><mo>+</mo><annotation-xml encoding="text/html"><b>b</b></annotation-xml></math>',
    '<svg><p>breakout</p></svg>', '<svg><font color=red>x</font></svg>', '<svg><font>x</font></svg>', '<svg><![CDATA[ a<b ]]></svg>',
    '<math/><svg/>x', '<svg><script>a</script></svg>', '<svg><a xlink:href="#x" xml:lang="en">l</a></svg>', '<math definitionURL="u"><mi>a</mi></math>',
    '<!-- c --><p>x<!-- d --></p>', '<?php x ?>', '<![CDATA[x]]>', '</3>', '<>', '<!DOCTYPE html><p>', '<html><body><p>x</body></html>',
    '<body class=x>y</body>', '<head><title>t</title></head>', '<frameset>', '<script>a<b</script><style>p{}</style>', '<textarea>\nx</textarea>',
    '<pre>\n\nx</pre>', '<listing>a</listing>', '<xmp><b></xmp>', '<iframe>&amp;</iframe>', '<noembed>x</noembed>', '<title>a&amp;b</title>',
    '<select><option>a<option>b</select>', '<select><optgroup><option>a</optgroup></select>', '<select><input></select>', '<option>x<option>y',
    '<ruby>a<rb>b<rt>c<rp>d<rtc>e</ruby>', '<object><p>x</object>', '<marquee>m</marquee>', '<applet>a</applet>',
    '<nobr>a<nobr>b</nobr>', '<a><b>x</a>', '<b><b><b><b>x</b></b></b></b>', '<p><b><i><u>x</p>y', '<em><p>x</em>y</p>',
    '<div class="a b" id=x data-x="&quot;&lt;\'">t</div>', '<p a=1 a=2 b>x</p>', '<p =x>', '<div\x00a=b>', 'a\x00b', '<p>a\rb\r\nc</p>',
    'x &amp; y &lt; z &gt; "q" \'a\'', '<p title="a&b">', '<custom-element foo=bar>c</custom-element>', '<div><span><em>deep</em></span></div>',
    '<li>a</li><li>b', '<dd>x', '<p><table></table>', '<a><table><td><a>x</table>', '<div><h3>a<h4>b</div>',
    '<main><article><section><nav>x</nav></section></article></main>', '<details><summary>s</summary>d</details>', '<search>s</search>',
    '<p>unclosed', '<div><div><div>', '<span>a</span', '<div class="', '<!-- unclosed', '<math><mtext><b>x</b></mtext></math>',
    '<svg><desc><svg><circle/></svg></desc></svg>', '<meta charset=utf-8><link rel=x>', '<base href=x><p>', '<noscript>x</noscript>',
    '<keygen><wbr><embed><area><param><source><track>', '<plaintext>abc', '<frame>', '<col>', '<caption>', '<tr><td>x',
    '<button><p>x</button>', '<address><p>x</address>', '<center>c</center>', '<menu><li>x</menu>', '<ol><li>a<ol><li>b</ol></ol>',
]
for h in docs:
    c(h, D)
    c(h, kind='normalize')

full_docs = [
    '<!DOCTYPE html><html><head><title>T</title></head><body><p>x</p></body></html>',
    '<!DOCTYPE html><p>x', '<p>quirks', '<!DOCTYPE html PUBLIC "-//W3C//DTD HTML 4.01 Transitional//EN">x',
    '<html lang=en><head><meta charset=utf-8></head><body>x</body></html>', '<!DOCTYPE html><html><head></head><body></body></html><!-- after -->',
    '<!DOCTYPE html><head><script>x</script><noscript><link></noscript></head><body>a</body>', '  <!DOCTYPE html>  <html> <head> </head> <body> x </body> </html> ',
    '<!DOCTYPE html><frameset><frame></frameset>', '<!DOCTYPE html><body><table><tr><td>a</td></tr></table></body>',
    '<!DOCTYPE html><title>t</title><p>x', '<html><body></body></html>text', '<!DOCTYPE html><head><template><p>x</template></head>',
    '<!DOCTYPE html><head></head><style>x</style>', '<!DOCTYPE html><meta http-equiv="Content-Type" content="text/html">',
]
for h in full_docs:
    c(h, D, kind='full')

# breadcrumb queries
html = '<div><p class="a">x<img id=1></p><figure><img id=2><figcaption><img id=3></figcaption></figure><ul><li><img id=4></ul></div>'
for q in ['img', 'IMG', 'p', {'breadcrumbs': ['figure', 'img']}, {'breadcrumbs': ['div', '*', 'img']}, {'breadcrumbs': ['figcaption', 'img']},
          {'breadcrumbs': ['img'], 'match_offset': 3}, {'breadcrumbs': ['li', 'img']}, {'breadcrumbs': ['body', 'div']}, {'breadcrumbs': ['html', 'body', 'div', 'p']},
          {'tag_name': 'img'}, {'class_name': 'a'}, {'tag_name': 'p', 'tag_closers': 'visit'}, {'tag_closers': 'visit'}, None,
          {'breadcrumbs': ['*']}, {'breadcrumbs': []}, {'breadcrumbs': ['p'], 'class_name': 'a'}, {'breadcrumbs': ['ul', '*', '*']}]:
    c(html, ('next_tag_loop', q))
c(html, ('next_tag', 'img'), ('get_breadcrumbs',), ('get_current_depth',), ('next_tag', {'breadcrumbs': ['figcaption', 'img']}), ('get_breadcrumbs',),
  ('matches_breadcrumbs', ['figure', '*', 'img']), ('matches_breadcrumbs', ['figure', 'img']), ('matches_breadcrumbs', []), ('expects_closer',))

# modifications and bookmarks
c('<div><p>a<p>b</div>', ('next_tag', 'p'), ('set_attribute', 'id', 'x'), ('add_class', 'c'), ('next_tag', 'p'), ('set_attribute', 'data-n', '2'), ('get_updated_html',))
c('<ul><li>a<li>b<li>c</ul>', ('next_tag', 'li'), ('set_bookmark', 'first'), ('next_tag', 'li'), ('next_tag', 'li'), ('get_attribute', 'id'), ('seek', 'first'),
  ('get_breadcrumbs',), ('set_attribute', 'id', 'one'), ('next_token',), ('get_modifiable_text',), ('has_bookmark', 'first'), ('release_bookmark', 'first'),
  ('has_bookmark', 'first'))
c('<div><span>a</span><span>b</span></div>', ('next_tag', 'span'), ('next_tag', 'span'), ('set_bookmark', 's2'), ('seek', 's2'), ('get_breadcrumbs',),
  ('next_token',), ('get_breadcrumbs',))
c('<table><tr><td>a</td></tr></table>', ('next_token',), ('next_token',), ('get_tag',), ('set_bookmark', 'v'), ('set_attribute', 'x', 'y'), ('get_attribute', 'x'),
  ('has_class', 'a'), ('class_list',), ('get_token_type',), ('is_tag_closer',))
c('<p>one</p><p>two</p>', ('next_tag',), ('set_bookmark', 'a'), ('next_tag',), ('set_bookmark', 'b'), ('seek', 'a'), ('get_breadcrumbs',), ('seek', 'b'),
  ('get_breadcrumbs',), ('seek', 'a'), ('add_class', 'first'), ('get_updated_html',))
c('<p>x</p>', ('next_token',), ('serialize',))
c('<b>1<p>2</b>3', D)
c('<a><p>x</a>', D)
c('<table><td>x', ('next_tag', 'td'), ('get_breadcrumbs',), ('get_current_depth',), ('get_last_error',))
c('<p>a</p>', ('next_token',), ('get_last_error',), ('get_namespace',), ('get_qualified_tag_name',))
c('<svg viewBox=x><foreignObject/></svg>', ('next_tag',), ('get_qualified_tag_name',), ('get_qualified_attribute_name', 'viewbox'), ('next_tag',),
  ('get_qualified_tag_name',), ('get_namespace',), ('get_breadcrumbs',))

# real core-block markup (from the interactivity fixtures) through normalize / dump
iapi = json.load(open(os.path.join(os.path.dirname(__file__), '..', 'fixtures', 'iapi_cases.json')))
for x in iapi:
    if len(x.get('html', '')) > 500:
        c(x['html'], kind='normalize')
        c(x['html'], D)
# large documents: internal bookmarks must be released (MAX_BOOKMARKS = 10 000)
c('<p>x</p>' * 6000, kind='normalize')
c('<div>' * 1500 + 'deep' + '</div>' * 1500, kind='normalize')
c('<ul>' + '<li><a href="#">i</a>' * 3000 + '</ul>', ('next_tag_loop', {'breadcrumbs': ['li', 'a'], 'match_offset': 2999}), ('get_last_error',))

# regressions: unknown-bookmark seek (PHP rewinds and compares null === null), virtual tokens
# reading comment text, bookmarks swallowed by a modifiable-text update, set_modifiable_text
# after a parse error.
c('<aside/></font>x', ('next_token',), ('next_token',), ('seek', 'n'), ('get_token_name',), ('next_token',), ('token',))
c('<p>a</p><p>b</p>', ('next_tag', 'p'), ('next_tag', 'p'), ('seek', 'missing'), ('token',), ('next_token',), ('token',))
c('<p>a</p>', ('seek', 'missing'), ('token',))
c('<p>a</p>', ('seek', 'missing'), ('token',), kind='full')
c('&amp;<b>x</b>', ('next_token',), ('set_modifiable_text', 'zz'), ('next_tag', 'listing'), ('seek', 'm'), ('token',), ('get_updated_html',))
c('&amp;<b>x</b>', ('next_token',), ('set_modifiable_text', 'zz'), ('next_tag', 'b'), ('set_bookmark', 'b'), ('next_token',), ('seek', 'b'), ('token',))
c('</textarea><COL class=&notit;><!----><MENU />', D)
c('<!-- c --><p>x', D, kind='full')
c('</3 funky><p>x', D, kind='full')
c('<?pi data?><p>x', D)
c('<!-- c --><table></style>x', ('next_tag', {'class_name': 'a'}), ('get_last_error',), ('set_modifiable_text', 'zz'), ('get_updated_html',))
c('<textarea>a</textarea><table></style>', ('next_tag', 'textarea'), ('set_modifiable_text', 'new'), ('next_tag', {'class_name': 'x'}), ('set_modifiable_text', 'bad'))

out = os.path.join(os.path.dirname(__file__), '..', 'fixtures', 'html_cases.json')
json.dump(cases, open(out, 'w'), ensure_ascii=False, indent=0)
print(len(cases), 'cases')
