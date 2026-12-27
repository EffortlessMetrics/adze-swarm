match = 1; case = 2; type = 3; _ = 4
match.x; match(x); match[x]; print(match, type=type)
match -x
match (x):
    case (1 | 2) as y, *_ if y: pass
    case [a, b] | (a, b): pass
    case []: pass
    case (): pass
    case (a): pass
    case {}: pass
    case {**r}: pass
    case {1: x, "a" "b": y, A.b: z, None: q, -1: w,}: pass
    case f.g(): pass

    # comment
    case "x" | b'y' | None | True | -1.5j: pass
match x, *y:
        case _: pass
match [
  1, ":", # c :
  2]: # d
    # e

    case 1,: pass
type = type (x)
type X = int
type X[*T = *A, **P = [int], Q: (a, b) = c] = list[T]
type in x
