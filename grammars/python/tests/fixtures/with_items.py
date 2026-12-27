with (a): pass
with (a, b): pass
with (a, b) as c: pass
with (a as b): pass
with (a as b,): pass
with (a) as b, (c): pass
with (yield): pass
with (a, b), c: pass
with (a := b, c): pass
with (a, *b): pass
with (a, b,): pass
with (a.b(c, d) as e, f[1:2],
      # comment as
      "as" as g): pass
with (a for a in b): pass
with a as (b, c), d as [e, *f], g as h.i[j]: pass
with (a if b else c): pass
with (a) + (b, c): pass
with (a, b)[0]: pass
with(a, b): pass
with (lambda a, b: c): pass
with (
    a.b(x for x in y),
    c
): pass
with (a, lambda: b): pass
with (lambda a, *b: c, d): pass
with (lambda a, *b: c): pass
with (lambda a, b=lambda x, y: 1: c, d as e): pass
with (lambda: a for a in b): pass
with \
(a() as b, c) \
: pass
with (a, b) \
: pass
