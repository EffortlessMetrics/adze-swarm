package generics

import "cmp"

type Number interface {
	~int | ~int64 | float64
}

type Pair[K comparable, V any] struct {
	Key K
	Val V
}

type Tree[T cmp.Ordered] struct {
	Left, Right *Tree[T]
	Value       T
	pairs       []Pair[string, T]
	Embedded[T]
}

type Generator struct {
	base
	Samples[trace.ProcID]
	Events[trace.ProcID]
	states map[trace.ID]*state[trace.ProcID]
}

type Vector [3]float64
type Matrix [size * 2][size]float64
type Set[T comparable] = map[T]struct{}

func Map[In, Out any](in []In, convert func(In) Out) []Out {
	out := make([]Out, 0, len(in))
	for _, value := range in {
		out = append(out, convert(value))
	}
	return out
}

func Sum[T Number](values ...T) (total T) {
	for _, v := range values {
		total += v
	}
	return
}

func (t *Tree[T]) Insert(value T) *Tree[T] {
	if t == nil {
		return &Tree[T]{Value: value}
	}
	switch c := cmp.Compare(value, t.Value); {
	case c < 0:
		t.Left = t.Left.Insert(value)
	case c > 0:
		t.Right = t.Right.Insert(value)
	}
	return t
}

func (p Pair[K, _]) With[R any](value R) Pair[K, R] {
	return Pair[K, R]{p.Key, value}
}

func use() {
	names := Map[int, string]([]int{1, 2, 3}, func(i int) string { return string(rune('a' + i)) })
	total := Sum[float64](1, 2.5)
	first := Sum(1, 2)
	less, more := a < b, c > (d)
	for i := range 10 {
		println(i, names[i], total, first, less, more)
	}
	for range 3 {
	}
}
