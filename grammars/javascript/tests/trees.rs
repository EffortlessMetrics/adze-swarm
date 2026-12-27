//! Checks the typed tree, not only acceptance. The expected trees were printed
//! by an independent JavaScript parser (acorn 8.19.2 with acorn-jsx 5.3.2) in
//! the format of `support::render`.

mod support;

use adze_javascript::grammar::parse;

fn assert_trees(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let program = parse(source).unwrap_or_else(|errors| panic!("{source:?}: {errors:?}"));
        assert_eq!(support::render(&program), *expected, "{source:?}");
    }
}

#[test]
fn test_realistic_source_files_match_the_expected_trees() {
    assert_trees(&[
        (
            include_str!("fixtures/cart.js"),
            include_str!("fixtures/cart.tree").trim_end(),
        ),
        (
            include_str!("fixtures/browser.js"),
            include_str!("fixtures/browser.tree").trim_end(),
        ),
        (
            include_str!("fixtures/server.js"),
            include_str!("fixtures/server.tree").trim_end(),
        ),
        (
            include_str!("fixtures/component.js"),
            include_str!("fixtures/component.tree").trim_end(),
        ),
        (
            include_str!("fixtures/orders.jsx"),
            include_str!("fixtures/orders.tree").trim_end(),
        ),
    ]);
}

#[test]
fn test_member_and_assignment_targets_match_the_expected_tree() {
    assert_trees(&[
        ("x.y = 2;", "(= (. x y) 2)"),
        ("a[0].b = c = d;", "(= (. ([] a 0) b) (= c d))"),
        (
            r#"a.b += 1, c["k"] ||= 2;"#,
            r#"(, (+= (. a b) 1) (||= ([] c "k") 2))"#,
        ),
        ("let z = x = 2;", "(let (= z (= x 2)))"),
        ("[a, b] = [b, a];", "(= (array a b) (array b a))"),
        (
            "({ a, b: c.d } = source);",
            "(= (object (prop a a) (prop b (. c d))) source)",
        ),
        ("x.default = y.class;", "(= (. x default) (. y class))"),
    ]);
}

#[test]
fn test_arrow_functions_match_the_expected_tree() {
    assert_trees(&[
        (
            "const inc = x => x + 1;",
            "(const (= inc (=> (params x) (+ x 1))))",
        ),
        (
            "(a, b = 2, ...rest) => { return a; };",
            "(=> (params a (= b 2) (... rest)) (block (return a)))",
        ),
        (
            "const f = () => ({ ok: true });",
            "(const (= f (=> (params) (object (prop ok true)))))",
        ),
        (
            "items.map(async ({ id }) => await load(id));",
            "(call (. items map) (async=> (params (object (prop id id))) (await (call load id))))",
        ),
        (
            "const add = a => b => a + b;",
            "(const (= add (=> (params a) (=> (params b) (+ a b)))))",
        ),
        (
            "f(x => x ? 1 : 2, 3);",
            "(call f (=> (params x) (? x 1 2)) 3)",
        ),
    ]);
}

#[test]
fn test_operator_grouping_match_the_expected_tree() {
    assert_trees(&[
        ("a + b * c - d / e;", "(- (+ a (* b c)) (/ d e))"),
        ("a ** b ** c;", "(** a (** b c))"),
        (
            "a || b && c | d ^ e & f;",
            "(|| a (&& b (| c (^ d (& e f)))))",
        ),
        ("a === b < c << 2 + 1;", "(=== a (< b (<< c (+ 2 1))))"),
        (
            r#"!a.b && typeof c === "x";"#,
            r#"(&& (! (. a b)) (=== (typeof c) "x"))"#,
        ),
        ("a ? b : c ? d : e;", "(? a b (? c d e))"),
        ("x = a ? b = 1 : c;", "(= x (? a (= b 1) c))"),
        ("a ?? b;", "(?? a b)"),
        (
            "- -a + +b - --c + d++;",
            "(+ (- (+ (neg (neg a)) (pos b)) (--pre c)) (post++ d))",
        ),
        (r#""k" in o === true;"#, r#"(=== (in "k" o) true)"#),
        ("new Foo(1).bar(2);", "(call (. (new Foo 1) bar) 2)"),
        ("new a.b.C;", "(new (. (. a b) C))"),
        (
            "x = delete a[b], void 0;",
            "(, (= x (delete ([] a b))) (void 0))",
        ),
    ]);
}

#[test]
fn test_calls_and_optional_chains_match_the_expected_tree() {
    assert_trees(&[
        (
            "a[b, c] = `${d, e}`;",
            "(= ([] a (, b c)) (template «» (, d e) «»))",
        ),
        (
            "a.of.in.class(b.new);",
            "(call (. (. (. a of) in) class) (. b new))",
        ),
        ("a?.b?.[c]?.(d);", "(?.call (?.[] (?. a b) c) d)"),
        (
            "f(...args, 1)(2)`t${x}u`;",
            "(tag (call (call f (... args) 1) 2) (template «t» x «u»))",
        ),
        (
            r#"import("m").then(m => m.default);"#,
            r#"(call (. (call import "m") then) (=> (params m) (. m default)))"#,
        ),
        (
            "module.exports.run.call(this);",
            "(call (. (. (. module exports) run) call) this)",
        ),
    ]);
}

#[test]
fn test_statement_bodies_match_the_expected_tree() {
    assert_trees(&[
        (
            "function f() { return log(), value; }",
            "(function f (params) (block (return (, (call log) value))))",
        ),
        (
            "while (a = next(), a) {}",
            "(while (, (= a (call next)) a) (block))",
        ),
        ("for (x in a, b) {}", "(for-in x (, a b) (block))"),
        ("for (x of (a, b)) {}", "(for-of x (, a b) (block))"),
        (
            "for ({ id } of rows) consume(id);",
            "(for-of (object (prop id id)) rows (call consume id))",
        ),
        (
            "switch (x) { case a, b: f(); default: g() }",
            "(switch x (case (, a b) (call f)) (case default (call g)))",
        ),
        ("if (a) b; else if (c) d; else e;", "(if a b (if c d e))"),
        ("if (a) if (b) c; else d;", "(if a (if b c d))"),
        (
            "for (let i = 0, n = 3; i < n; i++) {}",
            "(for (let (= i 0) (= n 3)) (< i n) (post++ i) (block))",
        ),
        ("for (;;) break;", "(for _ _ _ (break))"),
        (
            "for (const [k, v] of Object.entries(o)) f(k);",
            "(for-of (const (array k v)) (call (. Object entries) o) (call f k))",
        ),
        (
            "for (k in o) delete o[k];",
            "(for-in k o (delete ([] o k)))",
        ),
        ("do x--; while (x > 0);", "(do (post-- x) (> x 0))"),
        (
            "outer: while (1) { continue outer; }",
            "(label outer (while 1 (block (continue outer))))",
        ),
        (
            "switch (x) { case 1: case 2: f(); break; default: g(); }",
            "(switch x (case 1) (case 2 (call f) (break)) (case default (call g)))",
        ),
        (
            "try { a(); } catch { b(); } finally { c(); }",
            "(try (block (call a)) (catch (block (call b))) (finally (block (call c))))",
        ),
    ]);
}

#[test]
fn test_omitted_last_semicolons_match_the_expected_tree() {
    assert_trees(&[
        ("do { a() } while (b)", "(do (block (call a)) b)"),
        ("export default a", "(export-default a)"),
        (r#"import "m""#, r#"(import "m")"#),
        (
            "() => { do a(); while (b) };",
            "(=> (params) (block (do (call a) b)))",
        ),
        ("a = 1", "(= a 1)"),
        ("a; b; c", "a\nb\nc"),
        (
            "while (a) { b; if (c) d; return e }",
            "(while a (block b (if c d) (return e)))",
        ),
        (
            "function f() { return 1 }",
            "(function f (params) (block (return 1)))",
        ),
        (
            "const g = () => { h() };",
            "(const (= g (=> (params) (block (call h)))))",
        ),
        ("if (a) { throw b }", "(if a (block (throw b)))"),
    ]);
}

#[test]
fn test_literals_and_comments_match_the_expected_tree() {
    assert_trees(&[
        (
            r#"a = /[/\]]+\/x/gi.test(b) / 2 / c;"#,
            r#"(= a (/ (/ (call (. /[/\]]+\/x/gi test) b) 2) c))"#,
        ),
        (
            r#"`a${`b${c}`}\`d`;"#,
            r#"(template «a» (template «b» c «») «\`d»)"#,
        ),
        ("`$5 {x}`;", "(template «$5 {x}»)"),
        (
            "x = 0xFF + 0b11 + 0o17 + 1_000 + .5e-3;",
            "(= x (+ (+ (+ (+ 0xFF 0b11) 0o17) 1_000) .5e-3))",
        ),
        ("// line\na; /* block * / */ b; // end", "a\nb"),
        (r#""it's" + 'a"b';"#, r#"(+ "it's" 'a"b')"#),
    ]);
}

#[test]
fn test_classes_and_objects_match_the_expected_tree() {
    assert_trees(&[
        (
            "class A extends B.C { #n = 1; static s; static { f(); } constructor(x) { super(x); } get v() { return this.#n; } async *g() { yield* h(); } }",
            "(class A (. B C) (field #n 1) (static-field s) (static (block (call f))) (method constructor (params x) (block (call super x))) (get v (params) (block (return (. this #n)))) (async-method* g (params) (block (yield* (call h)))))",
        ),
        (
            r#"x = { a, "b-c": 1, [k]: 2, get d() { return 1; }, async e() {}, *f() {}, ...rest, };"#,
            r#"(= x (object (prop a a) (prop "b-c" 1) (prop (computed k) 2) (get d (params) (block (return 1))) (async-method e (params) (block)) (method* f (params) (block)) (... rest)))"#,
        ),
        (
            "x = class { get = 1; static async() {} };",
            "(= x (class _ _ (field get 1) (static-method async (params) (block))))",
        ),
        (
            "const { a, b: { c = 1 }, ...others } = o;",
            "(const (= (object (prop a a) (prop b (object (prop c (= c 1)))) (... others)) o))",
        ),
    ]);
}

#[test]
fn test_modules_match_the_expected_tree() {
    assert_trees(&[
        ("export default class A {}", "(export-default (class A _))"),
        (
            r#"export { a } from "m"; export default { b };"#,
            "(export (name a a) \"m\")\n(export-default (object (prop b b)))",
        ),
        (
            r#"import a, { b as c, d } from "m";"#,
            r#"(import (default a) (name b c) (name d d) "m")"#,
        ),
        (r#"import * as ns from "m";"#, r#"(import (* ns) "m")"#),
        (r#"import "side-effect";"#, r#"(import "side-effect")"#),
        (
            "let a, c; export { a as b, c };",
            "(let a c)\n(export (name a b) (name c c))",
        ),
        (r#"export * from "m";"#, r#"(export* "m")"#),
        (
            "export default function () {}",
            "(export-default (function _ (params) (block)))",
        ),
        ("export const x = 1;", "(export (const (= x 1)))"),
    ]);
}

#[test]
fn test_number_forms_match_the_expected_tree() {
    assert_trees(&[
        ("a = 10n + 0xFFn;", "(= a (+ 10n 0xFFn))"),
        ("a = 1_000n;", "(= a 1_000n)"),
        ("a = 0XFF + 0B11 + 0O17;", "(= a (+ (+ 0XFF 0B11) 0O17))"),
        (
            "a = 1_000.5 + 1_0e1_0 + 1_0.0_1;",
            "(= a (+ (+ 1_000.5 1_0e1_0) 1_0.0_1))",
        ),
        (
            "x = 1..toFixed() + 1.5.toFixed();",
            "(= x (+ (call (. 1. toFixed)) (call (. 1.5 toFixed))))",
        ),
        (
            "a = { 1n: b, 0XA: c };",
            "(= a (object (prop 1n b) (prop 0XA c)))",
        ),
        ("a = .1_2 + .5e1_0;", "(= a (+ .1_2 .5e1_0))"),
        ("077.toString();", "(call (. 077 toString))"),
        (
            "a = 077 + 078.5 + 0.0_1 + 0;",
            "(= a (+ (+ (+ 077 078.5) 0.0_1) 0))",
        ),
    ]);
}

#[test]
fn test_names_and_spaces_outside_ascii_match_the_expected_tree() {
    assert_trees(&[
        ("var é = 名前.ключ;", "(var (= é (. 名前 ключ)))"),
        ("class B { #é = 1; }", "(class B _ (field #é 1))"),
        ("let ͺ = 1;", "(let (= ͺ 1))"),
        ("class C { #ͺ = 1; }", "(class C _ (field #ͺ 1))"),
        ("a =\u{a0}1;", "(= a 1)"),
        ("\u{feff}a;", "a"),
        ("x = `é${é}`;", "(= x (template «é» é «»))"),
        ("if (éa) in_;", "(if éa in_)"),
        ("\u{2003}a\u{2028}+ b;", "(+ a b)"),
    ]);
}

#[test]
fn test_private_checks_new_target_and_module_strings_match_the_expected_tree() {
    assert_trees(&[
        (
            "function F() { if (!new.target) return new F(); }",
            "(function F (params) (block (if (! (. new target)) (return (new F)))))",
        ),
        (
            "class A { #x = 1; static is(o) { return #x in o && !(#x in this); } }",
            "(class A _ (field #x 1) (static-method is (params o) (block (return (&& (in #x o) (! (in #x this)))))))",
        ),
        (
            r#"import { "a-b" as b } from "m";"#,
            r#"(import (name "a-b" b) "m")"#,
        ),
        (
            r#"import { b } from "m"; export { b as "c d" };"#,
            r#"(import (name b b) "m")
(export (name b "c d"))"#,
        ),
        (r#"export * as "x y" from "m";"#, r#"(export* "x y" "m")"#),
    ]);
}

#[test]
fn test_jsx_elements_match_the_expected_tree() {
    assert_trees(&[
        ("const a = <br />;", "(const (= a (jsx br)))"),
        (
            r#"const el = <a className="x" data-id='1' disabled>text</a>;"#,
            r#"(const (= el (jsx a (attr className "x") (attr data-id '1') (attr disabled) «text»)))"#,
        ),
        (
            r#"return_(<><b>1</b> {" "} two</>);"#,
            r#"(call return_ (jsx _ (jsx b «1») « » (expr " ") « two»))"#,
        ),
        (
            "x = <Menu.Item.Label {...props} onClick={() => go(id)} />;",
            "(= x (jsx (. (. Menu Item) Label) (... props) (attr onClick (expr (=> (params) (call go id))))))",
        ),
        (
            r##"x = <svg:rect xlink:href="#a" />;"##,
            r##"(= x (jsx svg:rect (attr xlink:href "#a")))"##,
        ),
        (
            "x = <ul>{items.map(item => <li key={item.id}>{item.name}</li>)}</ul>;",
            "(= x (jsx ul (expr (call (. items map) (=> (params item) (jsx li (attr key (expr (. item id))) (expr (. item name))))))))",
        ),
        (
            "x = a < b ? <A /> : <B></B>;",
            "(= x (? (< a b) (jsx A) (jsx B)))",
        ),
        (
            "const f = () => <div>{`a ${b}`}</div>;",
            "(const (= f (=> (params) (jsx div (expr (template «a » b «»))))))",
        ),
        ("f(<a />, <b></b>);", "(call f (jsx a) (jsx b))"),
        (
            "x = <A b={{ c: 1 }} d={function () { return <e />; }} />;",
            "(= x (jsx A (attr b (expr (object (prop c 1)))) (attr d (expr (function _ (params) (block (return (jsx e))))))))",
        ),
        (
            "x = <this.type a:b />;",
            "(= x (jsx (. this type) (attr a:b)))",
        ),
    ]);
}

/// Text keeps its spaces, and `//` or `/*` inside it does not start a comment.
#[test]
fn test_jsx_text_and_expressions_match_the_expected_tree() {
    assert_trees(&[
        (
            "x = <p>https://example.com // not a comment</p>;",
            "(= x (jsx p «https://example.com // not a comment»))",
        ),
        (
            "x = <p>{scheme}//{host}/* text */{path}</p>;",
            "(= x (jsx p (expr scheme) «//» (expr host) «/* text */» (expr path)))",
        ),
        ("x = <p>{/* note */}{}</p>;", "(= x (jsx p (expr) (expr)))"),
        (
            "x = ok && <A /> || <B b=<C /> />;",
            "(= x (|| (&& ok (jsx A)) (jsx B (attr b (jsx C)))))",
        ),
        (
            r#"x = <label for="a" class='it"s' title="a \ b
c">&nbsp;“é”</label>;"#,
            r#"(= x (jsx label (attr for "a") (attr class 'it"s') (attr title "a \ b
c") «&nbsp;“é”»))"#,
        ),
        (r#"x = <a>'"`$ \n</a>;"#, r#"(= x (jsx a «'"`$ \n»))"#),
        (
            r#"x = <a><b> </b> <c/> // c
</a>;"#,
            r#"(= x (jsx a (jsx b « ») « » (jsx c) « // c
»))"#,
        ),
        (
            "x = <é-ß.名>{a}</é-ß.名>;",
            "(= x (jsx (. é-ß 名) (expr a)))",
        ),
        ("x = <a>{...list}</a>;", "(= x (jsx a (expr (... list))))"),
    ]);
}

#[test]
fn test_malformed_jsx_is_rejected() {
    for source in [
        "x = <a>;",
        "x = <a></b;",
        "x = <a>}</a>;",
        "x = <a>></a>;",
        "x = <a b=c />;",
        "x = <a {b} />;",
        "x = <a b={} />;",
        "x = <a b=\"c />;",
        "x = <a>{b</a>;",
        "x = <-a />;",
        "x = <a></a><b></b>;",
    ] {
        assert!(parse(source).is_err(), "accepted {source:?}");
    }
}

#[test]
fn test_malformed_programs_are_rejected() {
    for source in [
        "a b;",
        "a = ;",
        "a. ;",
        "a + ;",
        "f(a, , b);",
        "f(a;",
        "(a, b;",
        "x => ;",
        "if a) b;",
        "for (let i = 0; i < 3) {}",
        "function () {}",
        "class { }",
        "switch (x) { f(); }",
        "try { }",
        "let { a: } = b;",
        "x = { a: };",
        "`a${b`;",
        "a = /b;",
        "/* open",
        "import a from b;",
        "-a = 1;",
        "a++ = 1;",
        "break a b;",
        "a = 1_000m;",
        "77.toString();",
        "a = 0_1;",
        "a = 1__0;",
        "a = 1_;",
        "a = .1_;",
        "a = .1__2;",
        "a = 1._5;",
        "a = .5e_2;",
        "a = 1e5_;",
        "a = 0x_f;",
        "a = 0b1_;",
        "a = 0o1__2;",
        "a = 1_n;",
        "a = 01n;",
        "a = 1.5n;",
        "a = #x;",
        "a = #x + b;",
        "for (const x ofitems) {}",
        "for (x of a, b) {}",
        "f() of;",
        "}",
    ] {
        assert!(parse(source).is_err(), "accepted {source:?}");
    }
}

/// The README lists these forms as unsupported. Move one to a tree test when
/// the grammar learns it.
#[test]
fn test_documented_unsupported_forms_are_rejected() {
    for source in [
        "async(a);",
        "async => 1;",
        "x = { async };",
        "a = b || 'c' in {};",
        "x = {} + 1;",
        "a = class {} || b;",
        "a = b?.5:0;",
        "a = b && {} || c;",
    ] {
        assert!(parse(source).is_err(), "accepted {source:?}");
    }
}

/// A missing semicolon is added at a line break, a closing brace or the end.
#[test]
fn test_line_breaks_end_statements() {
    assert_trees(&[
        ("a = 1\nb = 2", "(= a 1)\n(= b 2)"),
        ("let a\nlet b\n", "(let a)\n(let b)"),
        ("f()\ng()\n", "(call f)\n(call g)"),
        ("a\n++b", "a\n(++pre b)"),
        ("if (a) b\nelse c", "(if a b c)"),
        ("do a()\nwhile (b)\nc", "(do (call a) b)\nc"),
        ("a // one\n/* two\n*/ b", "a\nb"),
        ("a /* x\n*/ b", "a\nb"),
        ("a\ninside", "a\ninside"),
        ("a\n!b", "a\n(! b)"),
        ("a\n.5", "a\n.5"),
        (
            "class A {\n  a = 1\n  b\n  c() {}\n  static d\n}",
            "(class A _ (field a 1) (field b) (method c (params) (block)) (static-field d))",
        ),
        (
            "import a from \"a\"\nexport { a }\nexport default a\n",
            "(import (default a) \"a\")\n(export (name a a))\n(export-default a)",
        ),
        (
            "const f = () => {\n  g()\n}\nf()",
            "(const (= f (=> (params) (block (call g)))))\n(call f)",
        ),
        ("throw a\n", "(throw a)"),
        ("var a = 1\n  , b = 2\nc", "(var (= a 1) (= b 2))\nc"),
        ("let x = a\n  ? b\n  : c\nd", "(let (= x (? a b c)))\nd"),
        ("if (a) { if (b) c }", "(if a (block (if b c)))"),
        ("if (a) b; else c", "(if a b c)"),
        ("a = {\n  b\n}\nc", "(= a (object (prop b b)))\nc"),
        ("a;\n;b", "a\n(empty)\nb"),
        ("for (;;) a\nb", "(for _ _ _ a)\nb"),
        ("a\r\nb", "a\nb"),
        ("debug\nlet e = 1", "debug\n(let (= e 1))"),
        (
            "x = function () {}\ny = 1",
            "(= x (function _ (params) (block)))\n(= y 1)",
        ),
        ("a--\nb", "(post-- a)\nb"),
        ("a\n--b", "a\n(--pre b)"),
    ]);
}

/// A line break right after these keywords ends the statement.
#[test]
fn test_line_breaks_after_jump_keywords_end_the_statement() {
    assert_trees(&[
        (
            "function f() {\n  return\n  (a)\n}",
            "(function f (params) (block (return) a))",
        ),
        (
            "function f() { return // note\n a }",
            "(function f (params) (block (return) a))",
        ),
        ("while (1) { break\na }", "(while 1 (block (break) a))"),
        (
            "x: while (1) { continue x\n}",
            "(label x (while 1 (block (continue x))))",
        ),
    ]);
}

/// The next token continues the expression, so no semicolon is added.
#[test]
fn test_line_breaks_inside_an_expression_continue_it() {
    assert_trees(&[
        ("a\n(b)", "(call a b)"),
        ("a\n[b]", "([] a b)"),
        ("a\n/b/c", "(/ (/ a b) c)"),
        ("a = b\n+ c", "(= a (+ b c))"),
        ("a\n.b\n?.c", "(?. (. a b) c)"),
        ("return_\n`x`", "(tag return_ (template «x»))"),
        ("a\nin b", "(in a b)"),
        ("a\ninstanceof b", "(instanceof a b)"),
        ("a\n!= b", "(!= a b)"),
        ("a\n.b", "(. a b)"),
        (
            "switch (a) { case 1: b\ncase 2: c }",
            "(switch a (case 1 b) (case 2 c))",
        ),
        ("a = b\n<c", "(= a (< b c))"),
    ]);
}

/// The language adds a semicolon in these programs because the next token does
/// not fit. The scanner cannot see that, so the input is refused.
#[test]
fn test_line_break_before_a_token_that_can_continue_is_rejected() {
    for source in ["let a\n(b)", "a++\n(b)", "class A { a\n[b] }"] {
        assert!(parse(source).is_err(), "accepted {source:?}");
    }
}

#[test]
fn test_missing_semicolons_without_a_line_break_are_rejected() {
    for source in [
        "a b",
        "a /* x */ b",
        "if (a) b else c",
        "do a while (b)",
        "a = \n;",
        "a.\n",
        "for (a\nb;c) {}",
        "f(a\nb)",
        "x = { a\nb }",
        "switch (a) { case 1: b case 2: c }",
        "/* open",
    ] {
        assert!(parse(source).is_err(), "accepted {source:?}");
    }
}

/// `async` is an ordinary name unless a function follows it.
#[test]
fn test_async_as_a_name_matches_the_expected_tree() {
    assert_trees(&[
        (
            "async.series(tasks, async)",
            "(call (. async series) tasks async)",
        ),
        (
            "async = async ? 1 : async in b",
            "(= async (? async 1 (in async b)))",
        ),
        (
            "async\nfunction f() {}",
            "async\n(function f (params) (block))",
        ),
        ("async\n(a)", "(call async a)"),
        (
            "for (const async of a) f(async)",
            "(for-of (const async) a (call f async))",
        ),
        ("asynchronous.x", "(. asynchronous x)"),
        ("x = async a => async", "(= x (async=> (params a) async))"),
        (
            "x = async /* c */ function () {}",
            "(= x (async-function _ (params) (block)))",
        ),
    ]);
}

#[test]
fn test_literals_on_the_right_of_an_operator_match_the_expected_tree() {
    assert_trees(&[
        ("a = 'b' in {}", "(= a (in 'b' (object)))"),
        ("a = b + 1 in {}", "(= a (in (+ b 1) (object)))"),
        (
            "a = b instanceof class {}",
            "(= a (instanceof b (class _ _)))",
        ),
        (
            "a = '' + function () {}",
            "(= a (+ '' (function _ (params) (block))))",
        ),
        ("a = b === {}", "(= a (=== b (object)))"),
        ("for (a in {}) b", "(for-in a (object) b)"),
    ]);
}

/// Text between tags keeps its line breaks and never gets a semicolon.
#[test]
fn test_line_breaks_around_jsx_match_the_expected_tree() {
    let cases = [
        "const a = <b>\n  c // d\n  {e}\n  f\n</b>\ng()",
        "const f = () => {\n  return <b />\n}\nf()",
        "x = <a\n  b\n  c={d}\n/>\ny",
    ];
    let with_semicolons = [
        "const a = <b>\n  c // d\n  {e}\n  f\n</b>;\ng();",
        "const f = () => {\n  return <b />;\n};\nf();",
        "x = <a\n  b\n  c={d}\n/>;\ny;",
    ];
    for (source, reference) in cases.iter().zip(with_semicolons) {
        assert_trees(&[(source, &support::render(&parse(reference).unwrap()))]);
    }
    assert_trees(&[
        ("a\n<b", "(< a b)"),
        ("<a />.props", "(. (jsx a) props)"),
        ("<a>b</a>?.c()", "(call (?. (jsx a «b») c))"),
        ("a = b < <c /> + 1", "(= a (< b (+ (jsx c) 1)))"),
    ]);
}

/// `static`, `get` and `set` modify a member on a later line. They are names
/// where no such member follows.
#[test]
fn test_class_modifiers_before_a_line_break_match_the_expected_tree() {
    let empty = "(params) (block)";
    for (members, expected) in [
        ("static\nrun() {}", format!("(static-method run {empty})")),
        ("static\nx\ny", "(static-field x) (field y)".into()),
        ("static // c\n{ a }", "(static (block a))".into()),
        ("static\n*x() {}", format!("(static-method* x {empty})")),
        ("get\nx() {}", format!("(get x {empty})")),
        ("static\nget\n#x() {}", format!("(static-get #x {empty})")),
        (
            "set\n[x](a) {}",
            "(set (computed x) (params a) (block))".into(),
        ),
        (
            "static static\nx() {}",
            format!("(static-field static) (method x {empty})"),
        ),
        ("async\nx() {}", format!("(field async) (method x {empty})")),
        ("get\n", "(field get)".into()),
        ("get\n;set\n= 1", "(field get) (field set 1)".into()),
        ("static\n() {}", format!("(method static {empty})")),
        ("getter\nx", "(field getter) (field x)".into()),
    ] {
        let source = format!("class C {{ {members} }}");
        assert_trees(&[(&source, &format!("(class C _ {expected})"))]);
    }
}

/// A semicolon on the line after a jump keyword is not a statement of its own.
#[test]
fn test_semicolon_on_the_line_after_a_jump_ends_it() {
    assert_trees(&[
        (
            "function f(x) { if (x) return\n; else work() }",
            "(function f (params x) (block (if x (return) (call work))))",
        ),
        ("while (1) { break\n; }", "(while 1 (block (break)))"),
        (
            "while (1) { continue\n/* a */; a }",
            "(while 1 (block (continue) a))",
        ),
    ]);
}

#[test]
fn test_unicode_spaces_and_line_breaks_match_the_expected_tree() {
    assert_trees(&[
        ("a = 1\u{2028}b = 2", "(= a 1)\n(= b 2)"),
        ("a // x\u{2028}b", "a\nb"),
        ("a /* \u{2029} */ b", "a\nb"),
        (
            "function f() { return\u{2028}a }",
            "(function f (params) (block (return) a))",
        ),
        ("a\n\u{a0}+ b", "(+ a b)"),
        ("a\n\u{feff}\u{3000}b", "a\nb"),
        ("a\nin\u{a0}b", "(in a b)"),
        ("async\u{a0}.b", "(. async b)"),
    ]);
}
