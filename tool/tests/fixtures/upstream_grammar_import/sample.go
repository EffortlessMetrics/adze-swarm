// Package sample covers syntax that needs lookahead, precedence or both.
package sample

import (
	"fmt"
	str "strings"
)

/* A block comment. */
type Pair[K comparable, V any] struct {
	Key   K `json:"key"`
	Value V
	*str.Builder
}

type Shape interface {
	Area() float64
	~int | ~string
}

const (
	first = iota + 1
	second
)

var table = map[string][]int{"a": {1, 2}, "b": {0x1F, 0b10, 1_000}}

func (p *Pair[K, V]) String() string { return fmt.Sprintf("%v=%v\n", p.Key, p.Value) }

func run(in <-chan int, out chan<- string, rest ...int) (n int, err error) {
	defer close(out)
	for i, v := range rest {
		if v := v * -2; v > 3 && !(i == 0) || v<<1 != 4 {
			n += v
		} else if x, ok := any(v).(fmt.Stringer); ok {
			out <- x.String()
		}
	}
	for i := 0; i < len(rest); i++ {
		go func(i int) { out <- string(rune('a' + i)) }(i)
	}
outer:
	for {
		select {
		case v, ok := <-in:
			if !ok {
				break outer
			}
			switch {
			case v > 0, v < -10:
				fallthrough
			default:
				n++
			}
		default:
			return n, nil
		}
	}
	p := &Pair[string, int]{Key: "k", Value: []int{1, 2, 3}[1:][0]}
	switch t := any(p).(type) {
	case nil:
	case *Pair[string, int], error:
		_ = t
	}
	return len(`raw
text`) + int(3.5e2) + (*p).Value, nil
}
