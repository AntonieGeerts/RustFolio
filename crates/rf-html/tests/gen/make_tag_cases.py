#!/usr/bin/env python3
"""Generates tests/fixtures/tag_cases.json: op scripts for WP_HTML_Tag_Processor."""
import json, os
cases = []
def c(html, *ops, kind='tag'):
    cases.append({'kind': kind, 'html': html, 'ops': [list(o) for o in ops]})

D = ('dump',)
# --- tokenization dumps over tricky markup
dumps = [
    '<div class="a b">text</div>',
    '<p>Hello <b>world</b>!</p>',
    'plain text only',
    '<!-- comment --><p>x</p>',
    '<!---->', '<!--->', '<!-->', '<!-- a --!> b', '<!-- unclosed',
    '<!DOCTYPE html><html><body>x</body></html>',
    '<!doctype HTML PUBLIC "-//W3C//DTD HTML 4.01//EN" "http://www.w3.org/TR/html4/strict.dtd">',
    '<![CDATA[ some ]]><p>',
    '<![CDATA[ x > y ]]>',
    '<?xml version="1.0"?><p>',
    '<?php echo 1; ?>',
    '<?wp-bit data ?>',
    '</3 funky>', '</#anything>', '</>', '<>', '<3 hearts', 'a < b > c',
    '<script>var a = "</div>";</script><p>',
    '<script><!-- <script> </script> --></script><b>',
    '<script>if (a<b) x--; </SCRIPT ><i>',
    '<style>p { color: red } </style><p>',
    '<textarea>\n<b>&amp; not tags</b></textarea>',
    '<textarea>\nline</textarea>',
    '<title>A &amp; B</title>',
    '<iframe><p>raw &amp;</p></iframe>',
    '<xmp>a<b>c</xmp>', '<noembed>x</noembed>', '<noframes>y</noframes>',
    '<pre>\nfirst newline</pre>', '<listing>\nx</listing>', '<pre>&#x0a;keep?</pre>',
    '<div attr=unquoted other=\'single\' third="double" bool>',
    '<div a="1" A="2" a="3">', '<div =foo>', '<div a=>', '<div/ a/b>', '<br/>', '<br />', '<div/>', '</br>', '</div class="x">',
    '<img src="a&amp;b" alt="&lt;&gt;&quot;" data-x="&notin; &notit; &not=">',
    '<a href="?a=1&copy=2&copy">', '<p title="&#x41;&#66;&#0;&#xD800;&#x110000;&#128;">',
    'text &amp; &lt; &copy &copy; &CounterClockwiseContourIntegral; &#128512; &#x1F600;',
    '<p>\x00null\x00</p>', '<p a\x00b="c\x00d">',
    '<div\n\tclass="x"\r\nid="y">', '<p>a\r\nb\rc</p>',
    '<div', '<div class="x', '<div class="x">text<', '<!DOCTYPE', '<script>never closes', '<textarea>abc', '<a href=x',
    '<svg><![CDATA[x]]></svg>', '<math><mi>x</mi></math>',
    '<ul><li>One<li>Two</ul>', '<table><tr><td>1</td></tr></table>',
    '<image src="x">', '<template><p>a</p></template>',
    ' \t\n &#x20;&#9; text', '&amp;', '&', '&#', '&#x', '&#x;', '&#;', '&#00;', '&#000065;', '&GT', '&GT;x&gt', '&ampx', '&amp;x',
]
for h in dumps:
    c(h, D)

# --- next_tag queries
html = '<div class="a"><p class="b c">x</p><P CLASS="B">y</P><span class="a b"></span><img class="a"></div>'
for q in [None, 'p', 'P', 'span', 'nope', {'class_name': 'a'}, {'class_name': 'B'}, {'tag_name': 'p', 'class_name': 'c'},
          {'tag_name': 'p', 'match_offset': 2}, {'match_offset': 3}, {'tag_closers': 'visit'}, {'tag_name': 'p', 'tag_closers': 'visit'},
          {'class_name': 'a', 'match_offset': 2}, {'match_offset': 0}, {'match_offset': -1}]:
    c(html, ('next_tag_loop', q))

# --- attribute updates
base = [
    '<div>', '<div id="x">', '<div class="a b c">', '<img src="a.png" alt="x"/>', '<div a b c>', '<div    >', '<div/>',
    '<div class="a" class="b" CLASS="c">', '<input type=text disabled value="v">', '<a href="http://x.com/?a=1&amp;b=2">',
    '<div id=foo data-foo="bar">x</div>', '<p\tclass="x"\n>',
]
sets = [
    ('set_attribute', 'id', 'new'), ('set_attribute', 'ID', 'UP'), ('set_attribute', 'data-x', '<"&\'>'),
    ('set_attribute', 'disabled', True), ('set_attribute', 'id', False), ('set_attribute', 'class', 'z'),
    ('set_attribute', 'href', 'javascript:alert(1)'), ('set_attribute', 'href', 'http://a.com/?x=1&y=2'),
    ('set_attribute', 'src', 'b c.png'), ('set_attribute', 'bad name', 'x'), ('set_attribute', 'a"b', 'x'),
    ('set_attribute', '', 'x'), ('set_attribute', 'data-empty', ''), ('set_attribute', 'title', '&amp; &copy;'),
    ('remove_attribute', 'id'), ('remove_attribute', 'class'), ('remove_attribute', 'nope'), ('remove_attribute', 'CLASS'),
    ('add_class', 'new'), ('add_class', 'a'), ('remove_class', 'a'), ('remove_class', 'b'), ('remove_class', 'nope'),
]
for h in base:
    for s in sets:
        c(h, ('next_tag',), s, ('get_attribute', s[1]), ('get_attribute', 'class'), ('get_attribute_names_with_prefix', ''))
# combinations
c('<div class="a b">', ('next_tag',), ('add_class', 'c'), ('remove_class', 'a'), ('add_class', 'a'), ('get_attribute', 'class'))
c('<div class="a b">', ('next_tag',), ('add_class', 'c'), ('set_attribute', 'class', 'x'), ('add_class', 'y'), ('get_attribute', 'class'))
c('<div class="a b">', ('next_tag',), ('remove_class', 'a'), ('remove_class', 'b'), ('get_attribute', 'class'), ('has_class', 'a'))
c('<div>', ('next_tag',), ('add_class', 'x'), ('add_class', 'x'), ('add_class', 'y'), ('class_list',), ('has_class', 'y'))
c('<div class="  a\tb\n  a  c ">', ('next_tag',), ('class_list',), ('add_class', 'd'), ('get_attribute', 'class'))
c('<div class="  a\tb\n  a  c ">', ('next_tag',), ('remove_class', 'b'))
c('<div class="&amp; &lt;x&gt;">', ('next_tag',), ('class_list',), ('add_class', '&'), ('has_class', '<x>'))
c('<div class="x">', ('next_tag',), ('set_attribute', 'id', 'a'), ('set_attribute', 'id', 'b'), ('remove_attribute', 'id'), ('get_attribute', 'id'))
c('<div class="x">', ('next_tag',), ('set_attribute', 'data-a', '1'), ('set_attribute', 'data-b', '2'), ('set_attribute', 'aria-c', '3'),
  ('get_attribute_names_with_prefix', 'data-'), ('get_attribute_names_with_prefix', 'DATA-'), ('get_attribute_names_with_prefix', 'cl'))
c('<div a="1"><div a="2"><div a="3">', ('next_tag',), ('set_attribute', 'a', 'x'), ('next_tag',), ('remove_attribute', 'a'), ('next_tag',), ('add_class', 'c'))
c('<p>one</p><p>two</p><p>three</p>', ('next_tag', 'p'), ('set_bookmark', 'first'), ('next_tag', 'p'), ('set_attribute', 'id', 'second'),
  ('next_tag', 'p'), ('add_class', 'third'), ('seek', 'first'), ('set_attribute', 'class', 'first-class'), ('get_attribute', 'class'),
  ('release_bookmark', 'first'), ('seek', 'first'))
c('<ul><li>a</li><li>b</li></ul>', ('next_tag', 'li'), ('set_bookmark', 'a'), ('add_class', 'long-class-name-here'), ('next_tag', 'li'),
  ('set_bookmark', 'b'), ('seek', 'a'), ('get_attribute', 'class'), ('seek', 'b'), ('set_attribute', 'data-x', 'y'), ('seek', 'a'), ('token',))
c('<div id="a"><span id="b"></span></div>', ('next_tag',), ('set_attribute', 'id', 'aaaaaaaaaaaaaa'), ('get_updated_html',), ('next_tag',),
  ('get_attribute', 'id'), ('set_attribute', 'id', ''), ('get_updated_html',), ('token',))
c('<div a="1" b="2" a="3" A="4">', ('next_tag',), ('remove_attribute', 'a'), ('get_attribute', 'a'))
c('<div a="1" b="2" a="3">', ('next_tag',), ('set_attribute', 'a', 'z'))
c('<div>', ('get_attribute', 'x'), ('set_attribute', 'x', 'y'), ('add_class', 'q'), ('next_tag',), ('next_tag',), ('set_attribute', 'x', 'y'))
c('</div>', ('next_tag', {'tag_closers': 'visit'}), ('is_tag_closer',), ('set_attribute', 'x', 'y'), ('add_class', 'a'), ('get_attribute_names_with_prefix', ''))
c('<div class="x" CLASS="y">', ('next_tag',), ('get_attribute', 'class'), ('remove_attribute', 'class'))
c('<p>Hello</p>', ('next_token',), ('next_token',), ('set_modifiable_text', '<b>&"\'</b>'), ('get_modifiable_text',))
c('<!-- old -->', ('next_token',), ('set_modifiable_text', ' new '), ('get_modifiable_text',))
c('<!-- old -->', ('next_token',), ('set_modifiable_text', '-->'))
c('<!-- old -->', ('next_token',), ('set_modifiable_text', '->x'))
c('<script>old()</script>', ('next_tag',), ('set_modifiable_text', 'var s = "</script><script>alert(1)";'), ('get_modifiable_text',))
c('<script type="text/plain">old</script>', ('next_tag',), ('set_modifiable_text', '</script>'), ('set_modifiable_text', 'ok'))
c('<script type="application/json">{}</script>', ('next_tag',), ('set_modifiable_text', '{"a":"</SCRIPT>"}'))
c('<script type="module">{}</script>', ('next_tag',), ('set_modifiable_text', '<script>'))
c('<style>a{}</style>', ('next_tag',), ('set_modifiable_text', 'b{} </style><x> </STYLE'), ('get_modifiable_text',))
c('<textarea>a</textarea>', ('next_tag',), ('set_modifiable_text', '\nx </textarea> y'), ('get_modifiable_text',))
c('<title>a</title>', ('next_tag',), ('set_modifiable_text', 'T </TITLE> &amp;'), ('get_modifiable_text',))
c('<iframe>a</iframe>', ('next_tag',), ('set_modifiable_text', '</iframe>'), ('set_modifiable_text', 'ok'))
c('<div>a</div>', ('next_tag',), ('set_modifiable_text', 'x'))
c('<?wp-bit data ?>', ('next_token',), ('get_tag',), ('set_modifiable_text', 'new data'), ('get_modifiable_text',))
c('<?wp-bit data ?>', ('next_token',), ('set_modifiable_text', ' lead'), ('set_modifiable_text', 'a>b'))
c('<!DOCTYPE html>', ('next_token',), ('get_doctype_info',))
for d in ['<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Transitional//EN" "http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd">',
          '<!DOCTYPE html PUBLIC "-//W3C//DTD HTML 4.01 Transitional//EN">', '<!DOCTYPE>', '<!DOCTYPE foo>', '<!doctype html system "about:legacy-compat">',
          '<!DOCTYPE html PUBLIC \'x\'>', '<!DOCTYPE html PUBLIC "unterminated>', '<!DOCTYPE html bogus>']:
    c(d, ('next_token',), ('get_doctype_info',))
c('<div><p>x</p></div>', ('next_tag', 'p'), ('get_tag',), ('get_qualified_tag_name',), ('next_token',), ('get_tag',), ('get_token_type',))
c('<svg><foreignobject/></svg>', ('next_tag',), ('change_parsing_namespace', 'svg'), ('next_tag',), ('get_qualified_tag_name',), ('get_qualified_attribute_name', 'viewbox'), ('get_namespace',))
c('<div class="a">', ('next_tag', {'class_name': 'a'}), ('has_class', 'A'), ('has_class', 'a'))
c('<div data-wp-interactive="x" data-wp-bind--hidden="!state.a" data-WP-text="state.t">', ('next_tag',), ('get_attribute_names_with_prefix', 'data-wp-'), ('get_attribute', 'DATA-WP-TEXT'))

# lexical update ordering / flushes when moving
c('<a><b><c>', ('next_tag',), ('set_attribute', 'x', '1'), ('add_class', 'k'), ('next_tag',), ('set_attribute', 'x', '2'), ('next_tag',), ('set_attribute', 'x', '3'), ('add_class', 'k3'))
c('<div><div><div>', ('next_tag',), ('set_bookmark', 'one'), ('next_tag',), ('next_tag',), ('set_attribute', 'id', 'three'), ('seek', 'one'), ('set_attribute', 'id', 'one'), ('get_updated_html',), ('next_tag',), ('next_tag',), ('get_attribute', 'id'))
c('<p>x</p>' * 3, ('next_tag',), ('set_bookmark', 'b1'), ('next_tag',), ('set_bookmark', 'b2'), ('next_tag',), ('set_bookmark', 'b3'), ('seek', 'b1'), ('remove_attribute', 'x'), ('add_class', 'aaaa'), ('seek', 'b3'), ('add_class', 'c'), ('seek', 'b2'), ('token',))

# PHP integer-array-key quirk for numeric class names
c('<div class="123 a">', ('next_tag',), ('add_class', '123'), ('add_class', '7'), ('remove_class', 'a'))
c('<div class="123 a">', ('next_tag',), ('remove_class', '123'))
c('<div class="0 01 -1">', ('next_tag',), ('remove_class', '01'), ('remove_class', '-1'), ('add_class', '0'))

os.makedirs(os.path.join(os.path.dirname(__file__), '..', 'fixtures'), exist_ok=True)
# regressions: overlapping duplicate-attribute removals (PHP substr() with a negative length)
c('<div class=a CLASS=b><b>t</b>', ('next_tag',), ('remove_class', 'a'), ('class_list',), ('add_class', ''))
c('<div a=1 A=2 a=3 class=a CLASS=b><b class=a>t</b>', ('next_tag',), ('set_attribute', 'poster', 'https://a.b/?a[]=1'), ('remove_class', 'a'),
  ('remove_class', 'a'), ('class_list',), ('add_class', ''), ('token',))
c('<p id=a ID=b id=c>x</p>', ('next_tag',), ('remove_attribute', 'id'), ('remove_attribute', 'id'), ('get_updated_html',))
c('<p id=a ID=b>x</p>', ('next_tag',), ('remove_attribute', 'id'), ('set_attribute', 'id', 'n'), ('remove_attribute', 'id'), ('get_updated_html',))

out = os.path.join(os.path.dirname(__file__), '..', 'fixtures', 'tag_cases.json')
json.dump(cases, open(out, 'w'), ensure_ascii=False, indent=0)
print(len(cases), 'cases ->', out)
