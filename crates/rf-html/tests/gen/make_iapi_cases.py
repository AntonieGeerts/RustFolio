#!/usr/bin/env python3
"""Generates tests/fixtures/iapi_cases.json (synthetic Interactivity API directive cases)."""
import json, os
cases = []
def c(html, state=None, config=None, derived=None):
    cases.append({'html': html, 'state': state or {}, 'config': config or {}, 'derived': derived or []})

S = {'myPlugin': {'open': True, 'closed': False, 'text': 'Hello <b>&amp;</b>', 'num': 42, 'float': 1.5, 'whole': 2.0, 'zero': 0,
                  'empty': '', 'str0': '0', 'list': ['a', 'b', 'c'], 'obj': {'a': 1, 'nested': {'deep': 'yes'}}, 'url': 'https://example.com/?a=1&b=2',
                  'color': 'red', 'items': [{'id': 1, 'name': 'One'}, {'id': 2, 'name': 'Two'}], 'nullv': None, 'cls': 'is-active'}}
I = 'data-wp-interactive="myPlugin"'
# bind
for ref in ['state.open', 'state.closed', '!state.open', '!state.closed', 'state.text', 'state.num', 'state.float', 'state.whole', 'state.zero', 'state.empty',
            'state.str0', 'state.list', 'state.obj', 'state.missing', 'state.nullv', 'state.list.length', 'state.text.length', 'state.obj.length', 'state.obj.nested.deep',
            'state.list.1', 'state.items.0.name', 'myPlugin::state.text', 'other::state.text', '!state.list', '!state.missing', 'state.url']:
    for attr in ['hidden', 'aria-expanded', 'data-x', 'href', 'value', 'title']:
        c(f'<div {I}><a data-wp-bind--{attr}="{ref}" {attr}="orig">x</a></div>', S)
c(f'<div {I}><input data-wp-bind--value="state.text" data-wp-bind--hidden="state.closed" data-wp-bind--onclick="state.text"></div>', S)
c(f'<div {I}><object data-wp-bind--data="state.url" data-wp-bind--width="state.num" data-wp-bind--data-foo="state.text"></object></div>', S)
c(f'<div {I}><a data-wp-bind--href---x="state.url" data-wp-bind="state.url" data-wp-bind--0="state.url">x</a></div>', S)
# class
for ref in ['state.open', 'state.closed', '!state.open', 'state.zero', 'state.str0', 'state.list', 'state.missing', 'state.text']:
    c(f'<div {I}><span class="foo bar" data-wp-class--active="{ref}" data-wp-class--bar="{ref}">x</span></div>', S)
c(f'<div {I}><span data-wp-class--a---one="state.open" data-wp-class--b---two="state.closed" class="b---two">x</span></div>', S)
c(f'<div {I}><span data-wp-class--is-Active="state.open">x</span></div>', S)
# style
for ref in ['state.color', 'state.missing', 'state.num', 'state.empty', 'state.open']:
    for style in ['', 'color:blue;', 'background: green; color : blue ;margin:0', 'background:url(http://x/y.png);color:blue']:
        sa = f' style="{style}"' if style else ''
        c(f'<div {I}><p data-wp-style--color="{ref}"{sa}>x</p></div>', S)
c(f'<div {I}><p data-wp-style--color="state.color" data-wp-style--background-color="state.color" style="color: blue">x</p></div>', S)
# text
for ref in ['state.text', 'state.num', 'state.float', 'state.whole', 'state.zero', 'state.open', 'state.list', 'state.missing', 'state.empty', '!state.open']:
    c(f'<div {I}><span data-wp-text="{ref}">old <b>content</b></span></div>', S)
c(f'<div {I}><span data-wp-text="">old</span><span data-wp-text--x="state.text">old2</span></div>', S)
c(f'<div {I}><span data-wp-text="state.text"><span>nested</span> text</span><span data-wp-text="state.num"></span></div>', S)
c(f'<div {I}><img data-wp-text="state.text"><p data-wp-text="state.text">a</p></div>', S)
# context
c('<div data-wp-interactive="myPlugin" data-wp-context=\'{"a":"A","nested":{"b":"B"}}\'><span data-wp-text="context.a"></span>'
  '<div data-wp-context=\'{"a":"A2"}\'><span data-wp-text="context.a"></span><span data-wp-text="context.nested.b"></span></div>'
  '<span data-wp-text="context.a"></span></div>', S)
c('<div data-wp-interactive="myPlugin" data-wp-context=\'other::{"a":"OTHER"}\'><span data-wp-text="context.a"></span><span data-wp-text="other::context.a"></span></div>', S)
c('<div data-wp-context=\'{"a":"noNs"}\'><span data-wp-interactive="myPlugin" data-wp-text="context.a"></span></div>', S)
c('<div data-wp-interactive="myPlugin" data-wp-context=\'not json\'><span data-wp-text="context.a">x</span></div>', S)
c('<div data-wp-interactive="myPlugin" data-wp-context=\'{"list":[1,2],"t":true}\'><span data-wp-bind--hidden="context.t" data-wp-text="context.list.length"></span></div>', S)
# interactive namespaces
c('<div data-wp-interactive=\'{"namespace":"myPlugin"}\'><span data-wp-text="state.text"></span></div>', S)
c('<div data-wp-interactive="myPlugin"><div data-wp-interactive="other"><span data-wp-text="state.text">o</span></div><span data-wp-text="state.text">m</span></div>', S)
c('<div data-wp-interactive="myPlugin"><div data-wp-interactive=""><span data-wp-text="state.text">o</span></div></div>', S)
c('<div data-wp-interactive="myPlugin"><div data-wp-interactive><span data-wp-text="state.text">o</span></div></div>', S)
c('<div data-wp-interactive="??"><span data-wp-text="state.text">o</span></div>', S)
c('<span data-wp-text="state.text">no ns</span>', S)
c('<div data-wp-interactive="my-plugin/sub_ns"><span data-wp-text="state.v">o</span></div>', {'my-plugin/sub_ns': {'v': 'sub'}})
# unbalanced / special
c(f'<div {I}><span data-wp-text="state.text">x</div>', S)
c(f'<div {I}><p data-wp-text="state.text">x</p></span></div>', S)
c(f'<div {I}><p data-wp-text="state.text">x</p>', S)
c(f'<div {I}><svg data-wp-bind--x="state.text"><g data-wp-text="state.text"></g></svg><span data-wp-text="state.text">x</span></div>', S)
c(f'<div {I}><math><mi data-wp-text="state.text">x</mi></math><br data-wp-bind--hidden="state.open"><input data-wp-bind--value="state.text"></div>', S)
c(f'<div {I}><textarea data-wp-bind--hidden="state.open">a</textarea><script data-wp-text="state.text">x</script></div>', S)
c(f'<div {I}><div data-wp-bind--hidden="state.open" data-wp-class--x="state.open" data-wp-style--color="state.color" data-wp-text="state.text" data-wp-context=\'{{"a":1}}\'>x</div></div>', S)
c('<div>no directives</div>', S)
c('<div data-wp-unknown="x">unknown</div>', S)
c(f'<div {I} data-wp-on--click="actions.go" data-wp-watch="callbacks.x"><button data-wp-on--click="actions.toggle">t</button></div>', S)
# each
c(f'<div {I}><ul><template data-wp-each="state.list"><li data-wp-text="context.item"></li></template></ul></div>', S)
c(f'<div {I}><ul><template data-wp-each--my-item="state.items"><li data-wp-text="context.myItem.name" data-wp-bind--data-id="context.myItem.id"></li></template></ul></div>', S)
c(f'<div {I}><ul><template data-wp-each="state.list"><li data-wp-text="context.item"></li><li>static</li></template></ul></div>', S)
c(f'<div {I}><ul><template data-wp-each="state.list">text<li></li></template></ul></div>', S)
c(f'<div {I}><ul><template data-wp-each="state.obj"><li data-wp-text="context.item"></li></template></ul></div>', S)
c(f'<div {I}><ul><template data-wp-each="state.missing"><li data-wp-text="context.item"></li></template><li>after</li></ul></div>', S)
c(f'<div {I}><ul><template data-wp-each="state.list"><li data-wp-text="context.item"></li></template><li data-wp-each-child="x">old</li></ul></div>', S)
c(f'<div {I}><template data-wp-each="state.items"><div><template data-wp-each--sub="state.list"><b data-wp-text="context.sub"></b></template><i data-wp-text="context.item.name"></i></div></template></div>', S)
c(f'<div {I}><template data-wp-each="state.list" data-wp-each--x="state.list"><li></li></template></div>', S)
c(f'<div {I}><template data-wp-each---uid="state.list"><li></li></template></div>', S)
c(f'<div {I}><template data-wp-each="state.list"><li data-wp-text="context.item"></template></div>', S)
c(f'<div {I} data-wp-context=\'{{"outer":"O"}}\'><template data-wp-each="state.list"><li data-wp-text="context.outer" data-wp-class--x="context.item"></li></template></div>', S)
# derived state
D = [{'ns': 'myPlugin', 'path': 'derived', 'returns': 'Derived!'}, {'ns': 'myPlugin', 'path': 'deep.value', 'returns': 7},
     {'ns': 'myPlugin', 'path': 'fromCtx', 'context_key': 'x'}, {'ns': 'myPlugin', 'path': 'fromState', 'state_key': 'color'},
     {'ns': 'myPlugin', 'path': 'isTrue', 'returns': True}, {'ns': 'myPlugin', 'path': 'list', 'returns': ['x', 'y']},
     {'ns': 'myPlugin', 'path': 'elId'}]
c(f'<div {I} data-wp-context=\'{{"x":"ctx-x"}}\'><span data-wp-text="state.derived"></span><span data-wp-text="state.deep.value"></span>'
  '<span data-wp-text="state.fromCtx"></span><span data-wp-text="state.fromState"></span><span data-wp-bind--hidden="!state.isTrue" data-wp-class--on="state.isTrue"></span>'
  '<ul><template data-wp-each="state.list"><li data-wp-text="context.item"></li></template></ul><b id="el-1" data-wp-text="state.elId"></b></div>', S, derived=D)
c(f'<div {I}><span data-wp-text="state.unused"></span></div>', S, derived=[{'ns': 'myPlugin', 'path': 'neverRead', 'returns': 1}])
c(f'<div {I}><span data-wp-text="state.derived.length"></span></div>', S, derived=[{'ns': 'myPlugin', 'path': 'derived', 'returns': 'abcd'}])
# config / state printing
c('<div>x</div>', {'a': {'x': 1}, 'b': {}, 'c': {'s': '</script>', 'u': 'é ', 'f': 0.5, 'w': 3.0}}, config={'a': {'k': [1, 2]}, 'e': {}})
c('<div>x</div>')
# directive name parsing
for name in ['data-wp-bind--x---y', 'data-wp-bind----x', 'data-wp--bind', 'data-wp-bind---', 'data-wp-bind--a--b', 'data-wp-bind--a----b', 'data-wp-bind--a---b---c', 'data-wp-bind--a.b', 'data-wp-bind--x-']:
    c(f'<div {I}><a {name}="state.text">x</a></div>', S)
# multiple binds ordering
c(f'<div {I}><a data-wp-bind--title---b="state.color" data-wp-bind--title="state.text" data-wp-bind--title---a="state.num" data-wp-bind--10="state.num" data-wp-bind--9="state.num">x</a></div>', S)
c('<div data-wp-interactive="myPlugin"><p data-wp-text="myPlugin::state.text"></p><p data-wp-text="state.text" data-wp-interactive="nope"></p></div>', S)
out = os.path.join(os.path.dirname(__file__), '..', 'fixtures', 'iapi_cases.json')
json.dump(cases, open(out, 'w'), ensure_ascii=False, indent=0)
print(len(cases), 'cases')
