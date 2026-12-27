x = 0xFF_ff + 0o17 + 0b1_0 + 1_000.5e-3 + .5 + 1. + 1e10j + 10j + 00 + 1.e5
x = not a is not b, a not in b, not not a, a if b else c if d else e, a or b and c or not d
x = -a ** -b ** c, (-a) ** b, ~a + -b * +c, await_ @ b // c % d << e >> f & g ^ h | i
x = a < b < (c < d) < e, (a and b) and c, a and (b and c)
x = lambda: 1, lambda *a, b=1, **c: 2, lambda a, /, b, *, c: 3, lambda: (yield), lambda x: lambda y: x
x[a, b], x[a,], x[*a], x[a:b, c], x[::], x[:, 1], x[a:=1], x[()], x[1:2:3]
f(*a, *b, c, d=1, **e, **f); f(x for x in y); f(a, b := 1,); f(a)(b)[c].d
print(*a, sep='', end="" if x else "y")
(a), (a,), (), (a, b), (*a, b), [*a], [a,], {*a}, {**a}, {a: b, **c,}, {a, b,}, {a: b for a in c}, {a for a in b}
[x for x, in y for *a, b in c if d if e], [x async for x in y], [[y for y in x] for x in z]
a.b[c].d, *e = f; a = b = c, d = yield; a += yield b; a: int; a.b: int = 1, 2; (a): int = 1
(yield from a), (yield a, b)
del a, b[c], (d, e); del (a); assert a, b; raise; raise a from b; global g, h; import a.b as c, d; from . import x; from ...a.b import (c as d, e,); from .... import f; from .a import *
@a.b(c)
@(d)[0]
@e if f else g
class A(B, metaclass=C, *d, **e): x = 1
class A[T](): pass
@a
async def f(*, a: int = 1, **k): return
async def f():
    async for x in y: pass
    else: pass
    async with a, b as c: await d ** 2; -await e
    return *a, b
for x in *a, b: pass
for (a, b), c.d in e: continue
else: pass
while a: break
else: pass
try: a
except (A, B) as e: b
except C: pass
except: c
else: d
finally: e
try: a
except* A as e: b
try: a
finally: b
def f[T: int, *U, **V](a, *args: *U, b: T = ..., **k: V) -> "x": ...
x = a if b else lambda: c
x = é + 日本
if (n := len(a)) > 1: pass
elif x: pass
x = (  # c
  1 +  # d

  2)
print >>f, x
