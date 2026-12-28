package expressions

var decimal, hex, octal, binary, legacy = 1_000, 0xFF_ff, 0o17, 0b1010, 0755
var floats = []float64{1.5, .5, 1., 1e9, 6.02E+23, 0x1p-2, 0X1.8P1}
var imaginary = 2i + 1.5i
var runes = []rune{'a', '\n', '\'', '\\', '\x41', '\u00e9', '世', '"'}
var text = "say \"hi\"\t// not a comment" + `raw \ text
over lines /* still text */`

var points = map[string][]struct{ X, Y int }{
	"origin": {{0, 0}},
	"unit":   {{X: 1}, {Y: 1}},
}
var table = [...][2]int{0: {1, 2}, 5: {3, 4}}

func precedence(a, b, c, d int, p *int, s []int) bool {
	x := a + b*c - d/2%3
	y := a<<2 | b&^c ^ d&0xf
	z := -a * -b
	x += y &^ z
	x <<= 1
	*p = *p * *p
	s[0], s[1] = s[1], s[0]
	t := s[1:]
	t = s[:2]
	t = s[1:2:3]
	t = s[:]
	return a == b && !(c != d) || a < b && b <= c || a-1 >= -d
}

func conversions(v interface{}, r any) {
	b := []byte("text")
	n := (*int)(nil)
	f := func(a, b int) int { return a + b }(1, 2)
	e := interface{ Error() string }(nil)
	k, ok := v.(map[string]int)
	m := v.(*T).field.Method(b...)[0]
	fn := (func())(nil)
	switch t := v.(type) {
	case nil:
	case int, *string, []byte:
		_ = t
	case func(int) error, chan int, map[string]any:
	default:
	}
	switch v.(type) {
	}
	switch x := compute(); x.(type) {
	case interface{}:
	}
	switch x := f; x {
	}
	if v == (T{1}) {
	}
	for _, name := range []string{"a", "b"} {
		println(name)
	}
	for i, j := 0, len(b)-1; i < j; i, j = i+1, j-1 {
	}
	for ; ok; {
	}
	for ok {
		break
	}
	if f := func() bool { return true }; f() { return }
	var a [4]int; var c, d = 1, 2
	call(
		a,
		c,
	)
	builder.
		Add(1).
		Add(2)
	/* block */ total /* inside */ := 1 /* after */
}

func external(x int) (y int)

func types(a, b int, c ...string) (func(int) (int, error), [2]*pkg.T, error)
func unnamed(int, ...pkg.T) (err error)
func nested(f func(func()) func() int, m map[pkg.K][]chan<- (chan int))

var makers = map[string]func() *pkg.T{"a": func() *pkg.T { return nil }}
var lists = []func(int) *List[int]{nil}
var grouped = [2]func() (pkg.T){}
var pointers = (func() *T)(nil)

func lineEnds(p *int, a int) {
	var f func()
	*p = 3
	var g func(int)
	(a) = 4
}
