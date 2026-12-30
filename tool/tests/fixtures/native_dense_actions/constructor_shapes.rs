// Constructors whose fields are lists, optional parts or a single named rule.
// Every row states the exact value. The document route must agree with it.
use adze::document::ParseOutcome;
use adze::errors::ParseErrorReason;

macro_rules! check {
    ($grammar:ident, $root:ty, $source:expr, $expected:expr) => {{
        let source: &str = $source;
        let expected = $expected;
        let direct = $grammar::parse(source).unwrap_or_else(|e| panic!("{source:?}: {e:?}"));
        assert_eq!(direct, expected, "{source:?}");
        let document = $grammar::parse_document(source).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert_eq!(document.ast::<$root>().unwrap(), expected, "{source:?}");
    }};
}

#[adze::grammar("shape_values")]
mod values {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Value {
        Object(
            #[adze::leaf(text = "{")] (),
            #[adze::delimited(#[adze::leaf(text = ",")] ())] Vec<Pair>,
            #[adze::leaf(text = "}")] (),
        ),
        Array(
            #[adze::leaf(text = "[")] (),
            #[adze::delimited(#[adze::leaf(text = ",")] ())] Vec<Value>,
            #[adze::leaf(text = "]")] (),
        ),
        Number(#[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())] u32),
        #[adze::leaf(text = "null")]
        Null,
    }
    #[derive(Debug, PartialEq)]
    pub struct Pair {
        #[adze::leaf(pattern = r"[a-z]+", transform = |v| v.to_string())]
        pub key: String,
        #[adze::leaf(text = ":")]
        pub colon: (),
        pub value: Value,
    }
    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _ws: (),
    }
}

#[test]
fn lists_do_not_hide_the_delimiters_around_them() {
    use values::Value::{self, Array, Null, Number, Object};
    let array = |items| Array((), items, ());
    let object = |pairs: Vec<(&str, Value)>| {
        let pair = |(key, value): (&str, Value)| values::Pair {
            key: key.into(),
            colon: (),
            value,
        };
        Object((), pairs.into_iter().map(pair).collect(), ())
    };
    for (source, expected) in [
        ("[]", array(vec![])),
        ("{}", object(vec![])),
        ("[2]", array(vec![Number(2)])),
        ("[1, null ,3]", array(vec![Number(1), Null, Number(3)])),
        ("[[ ],{}]", array(vec![array(vec![]), object(vec![])])),
        (
            "{ a: [1], b: {c: null} }",
            object(vec![
                ("a", array(vec![Number(1)])),
                ("b", object(vec![("c", Null)])),
            ]),
        ),
    ] {
        check!(values, Value, source, expected);
    }
    for source in ["[}", "{]", "[1,]", "[,]", "{a:}", "[1", "]"] {
        assert!(values::parse(source).is_err(), "{source:?}");
    }
}

#[adze::grammar("shape_statements")]
mod statements {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Program {
        pub items: Vec<Item>,
    }
    #[derive(Debug, PartialEq)]
    pub enum Item {
        // Three slots: a tie on arity, distinguished by the first token.
        Return(
            #[adze::leaf(text = "return")] (),
            Option<Number>,
            #[adze::leaf(text = ";")] (),
        ),
        Print(
            #[adze::leaf(text = "print")] (),
            Vec<Number>,
            #[adze::leaf(text = ";")] (),
        ),
        // The same first token as `Print`, distinguished by the last one.
        Trace(
            #[adze::leaf(text = "print")] (),
            Vec<Number>,
            #[adze::leaf(text = "!")] (),
        ),
        // The tokens of this arm and the next one are in different slots.
        Label(Number, #[adze::leaf(text = ":")] (), Number),
        Named {
            #[adze::leaf(text = "let")]
            keyword: (),
            #[adze::leaf(text = "mut")]
            mutable: Option<()>,
            #[adze::leaf(text = ".")]
            end: (),
        },
    }
    #[derive(Debug, PartialEq)]
    pub struct Number {
        #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
        pub value: u32,
    }
    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _ws: (),
    }
}

#[test]
fn optional_and_repeated_parts_keep_their_constructor() {
    use statements::Item::{Label, Named, Print, Return, Trace};
    use statements::{Number, Program};
    let n = |value| Number { value };
    let named = |mutable| Named {
        keyword: (),
        mutable,
        end: (),
    };
    for (source, items) in [
        ("", vec![]),
        ("return;", vec![Return((), None, ())]),
        ("return 7;", vec![Return((), Some(n(7)), ())]),
        ("print;", vec![Print((), vec![], ())]),
        ("print 1 2;", vec![Print((), vec![n(1), n(2)], ())]),
        ("print!", vec![Trace((), vec![], ())]),
        ("print 1 !", vec![Trace((), vec![n(1)], ())]),
        ("1 : 2", vec![Label(n(1), (), n(2))]),
        ("let.", vec![named(None)]),
        ("let mut .", vec![named(Some(()))]),
        (
            "return; print 3 ! let. return 4;",
            vec![
                Return((), None, ()),
                Trace((), vec![n(3)], ()),
                named(None),
                Return((), Some(n(4)), ()),
            ],
        ),
    ] {
        check!(statements, Program, source, Program { items });
    }
}

#[adze::grammar("shape_precedence")]
mod precedence {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Item {
        #[adze::prec(1)]
        Maybe(
            #[adze::leaf(text = "a")] (),
            #[adze::leaf(text = "+")] Option<()>,
            #[adze::leaf(text = ";")] (),
        ),
        #[adze::prec_left(2)]
        Many(
            #[adze::leaf(text = "b")] (),
            #[adze::leaf(text = "+")] Vec<()>,
            #[adze::leaf(text = ";")] (),
        ),
        #[adze::prec_right(3)]
        Last {
            #[adze::leaf(text = "c")]
            first: (),
            #[adze::leaf(text = "+")]
            last: Option<()>,
        },
    }
}

#[test]
fn precedence_keeps_optional_and_repeated_tokens() {
    use precedence::Item::{self, Last, Many, Maybe};
    let last = |last| Last { first: (), last };
    for (source, expected) in [
        ("a;", Maybe((), None, ())),
        ("a+;", Maybe((), Some(()), ())),
        ("b;", Many((), vec![], ())),
        ("b+;", Many((), vec![()], ())),
        ("b+++;", Many((), vec![(); 3], ())),
        ("c", last(None)),
        ("c+", last(Some(()))),
    ] {
        check!(precedence, Item, source, expected);
    }
    for source in ["a++;", "a", "b+", "c++"] {
        assert!(precedence::parse(source).is_err(), "{source:?}");
    }
}

#[adze::grammar("shape_named_field")]
mod named_field {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Item {
        Pair { inner: Pair },
        Boxed { inner: Box<Word> },
        Nested { inner: Inner },
        Tuple(Other),
    }
    #[derive(Debug, PartialEq)]
    pub struct Pair {
        #[adze::leaf(text = "a")]
        pub left: (),
        #[adze::leaf(text = "b")]
        pub right: (),
    }
    #[derive(Debug, PartialEq)]
    pub struct Word {
        #[adze::leaf(text = "w")]
        pub word: (),
    }
    #[derive(Debug, PartialEq)]
    pub enum Inner {
        #[adze::leaf(text = "x")]
        X,
        Y(#[adze::leaf(text = "y")] (), #[adze::leaf(text = "z")] ()),
    }
    #[derive(Debug, PartialEq)]
    pub struct Other {
        #[adze::leaf(text = "o")]
        pub other: (),
        #[adze::leaf(text = "o")]
        pub again: (),
    }
}

#[test]
fn one_named_field_keeps_its_constructor() {
    use named_field::{Inner, Item, Other, Pair, Word};
    let (left, right, word, other, again) = ((), (), (), (), ());
    for (source, expected) in [
        (
            "ab",
            Item::Pair {
                inner: Pair { left, right },
            },
        ),
        (
            "w",
            Item::Boxed {
                inner: Box::new(Word { word }),
            },
        ),
        ("x", Item::Nested { inner: Inner::X }),
        (
            "yz",
            Item::Nested {
                inner: Inner::Y((), ()),
            },
        ),
        ("oo", Item::Tuple(Other { other, again })),
    ] {
        check!(named_field, Item, source, expected);
    }
    // The wrapper owns the field in the document tree.
    let document = named_field::parse_document("ab").unwrap();
    let mut node = document.tree().root();
    while node.kind_name() != Some("Item_Pair") {
        node = node.child(0).unwrap();
    }
    let inner = node.child(0).unwrap();
    assert_eq!(inner.kind_name(), Some("Pair"));
    assert_eq!(inner.field_name(), Some("inner"));
    let errors = named_field::parse("a").unwrap_err();
    assert!(
        !errors
            .iter()
            .any(|e| matches!(e.reason, ParseErrorReason::ConversionFailed(_)))
    );
}

#[adze::grammar("shape_spans")]
mod spans {
    use adze::Spanned;
    #[adze::language]
    #[derive(Debug)]
    pub struct Program {
        pub items: Vec<Spanned<Outer>>,
    }
    #[derive(Debug)]
    pub struct Outer {
        #[adze::leaf(text = "outer")]
        pub outer: (),
        pub inner: Spanned<Inner>,
    }
    #[derive(Debug)]
    pub struct Inner {
        #[adze::leaf(text = "é")]
        pub inner: (),
        #[adze::leaf(text = "?")]
        pub mark: Option<()>,
        #[adze::leaf(text = "!")]
        pub bangs: Vec<()>,
    }
    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _ws: (),
    }
    #[adze::extra]
    #[allow(dead_code)]
    struct Comment {
        #[adze::leaf(pattern = r"//[^\n]*")]
        _comment: (),
    }
}

/// An absent part is recorded at the next token. Neither the value that ends
/// in it nor an enclosing value covers the trivia in between.
#[test]
fn a_trailing_absence_does_not_extend_the_span() {
    let source = "outer é \n// note\n outer é ?\n  outer é ! !  outer é";
    let expected = [
        ("outer é", "é"),
        ("outer é ?", "é ?"),
        ("outer é ! !", "é ! !"),
        ("outer é", "é"),
    ];
    let document = spans::parse_document(source).unwrap();
    for program in [
        spans::parse(source).unwrap(),
        document.ast::<spans::Program>().unwrap(),
    ] {
        let found: Vec<_> = program
            .items
            .iter()
            .map(|item| {
                let inner = item.value.inner.span;
                (&source[item.span.0..item.span.1], &source[inner.0..inner.1])
            })
            .collect();
        assert_eq!(found, expected);
    }
}

// Both variants start with the same list, so the parser keeps a conflict and
// the GLR profile runs the streaming parser. Its tree retains the hidden node
// around a present optional part.
#[adze::grammar("shape_named_optional")]
mod named_optional {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Item {
        #[adze::prec(1)]
        Set {
            #[adze::leaf(text = "set")]
            keyword: (),
            values: Vec<Number>,
            #[adze::leaf(text = "!")]
            mark: (),
            #[adze::leaf(text = "+")]
            plus: Option<()>,
            #[adze::leaf(text = ":")]
            colon: (),
            last: Option<Number>,
        },
        #[adze::prec(1)]
        Unset {
            #[adze::leaf(text = "set")]
            keyword: (),
            values: Vec<Number>,
            #[adze::leaf(text = "?")]
            mark: (),
            #[adze::leaf(text = "+")]
            plus: Option<()>,
        },
    }
    #[derive(Debug, PartialEq)]
    pub struct Number {
        #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
        pub value: u32,
    }
    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _ws: (),
    }
}

/// A short operator in a precedence variant carries no field name. Looking for
/// it must not run past a later optional field that is present.
#[test]
fn a_present_optional_field_survives_an_unnamed_operator_before_it() {
    use named_optional::{Item, Number};
    let values = |values: &[u32]| values.iter().map(|&value| Number { value }).collect();
    let set = |list: &[u32], plus, last: Option<u32>| Item::Set {
        keyword: (),
        values: values(list),
        mark: (),
        plus,
        colon: (),
        last: last.map(|value| Number { value }),
    };
    let unset = |list: &[u32], plus| Item::Unset {
        keyword: (),
        values: values(list),
        mark: (),
        plus,
    };
    for (source, expected) in [
        ("set ! :", set(&[], None, None)),
        ("set 1 2 ! + :", set(&[1, 2], Some(()), None)),
        ("set 1 ! : 3", set(&[1], None, Some(3))),
        ("set ! + : 3", set(&[], Some(()), Some(3))),
        ("set 1 ?", unset(&[1], None)),
        ("set ? +", unset(&[], Some(()))),
    ] {
        check!(named_optional, Item, source, expected);
    }
}

// Variants of one length whose tokens do not tell them apart. Each keeps its
// own node, so the parser's choice reaches the typed value.
#[adze::grammar("shape_same_length")]
mod same_length {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Name(Name),
        #[adze::prec(9)]
        Group(
            #[adze::leaf(text = "(")] (),
            Box<Call>,
            #[adze::leaf(text = ")")] (),
        ),
    }
    #[derive(Debug, PartialEq)]
    pub enum Call {
        // No token at all, in either field order and either syntax.
        Table(Name, Table),
        Text {
            name: Name,
            #[adze::skip(5)]
            hidden: u8,
            text: Text,
        },
        // Its token cannot rule out the two above.
        Mark(Name, #[adze::leaf(text = "!")] ()),
        // Another length, and a token of its own.
        Index(
            Name,
            #[adze::leaf(text = "[")] (),
            Name,
            #[adze::leaf(text = "]")] (),
        ),
        // The first two share a token. The third holds it and one more.
        Set(#[adze::leaf(text = "set")] (), Name, Table),
        Put(#[adze::leaf(text = "set")] (), Name, Text),
        Clear(
            #[adze::leaf(text = "set")] (),
            Name,
            #[adze::leaf(text = "-")] (),
        ),
        Drop(#[adze::leaf(text = "drop")] (), Name, Table),
        // A token that can be absent.
        Many(Table, #[adze::leaf(text = "x")] Vec<()>),
        More(Text, #[adze::leaf(text = "?")] Option<()>),
    }
    #[derive(Debug, PartialEq)]
    pub struct Name {
        #[adze::leaf(pattern = r"[a-z]+", transform = |v| v.to_string())]
        pub value: String,
    }
    #[derive(Debug, PartialEq)]
    pub struct Table {
        #[adze::leaf(text = "{")]
        pub open: (),
        #[adze::leaf(text = "}")]
        pub close: (),
    }
    #[derive(Debug, PartialEq)]
    pub struct Text {
        #[adze::leaf(pattern = "\"[^\"]*\"", transform = |v| v.to_string())]
        pub value: String,
    }
    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _ws: (),
    }
}

#[test]
fn variants_of_one_length_need_no_token_of_their_own() {
    use same_length::Call::{self, *};
    use same_length::{Expr, Name, Table as T, Text as Quoted};
    let name = |value: &str| Name {
        value: value.into(),
    };
    let table = || T {
        open: (),
        close: (),
    };
    let quoted = |value: &str| Quoted {
        value: value.into(),
    };
    let text = |of: &str, value| Text {
        name: name(of),
        hidden: 5,
        text: quoted(value),
    };
    let group = |call: Call| Expr::Group((), Box::new(call), ());
    for (source, expected) in [
        ("f", Expr::Name(name("f"))),
        ("(f{})", group(Table(name("f"), table()))),
        ("(f \"x\")", group(text("f", "\"x\""))),
        ("( f! )", group(Mark(name("f"), ()))),
        ("(f[g])", group(Index(name("f"), (), name("g"), ()))),
        ("(set f {})", group(Set((), name("f"), table()))),
        ("(set f \"\")", group(Put((), name("f"), quoted("\"\"")))),
        ("(set f -)", group(Clear((), name("f"), ()))),
        ("(drop f {})", group(Drop((), name("f"), table()))),
        ("({})", group(Many(table(), vec![]))),
        ("({} x x)", group(Many(table(), vec![(); 2]))),
        ("(\"y\")", group(More(quoted("\"y\""), None))),
        ("(\"y\" ?)", group(More(quoted("\"y\""), Some(())))),
    ] {
        check!(same_length, Expr, source, expected);
    }
    for source in ["(f)", "(f{)", "(set f)", "(drop f \"x\")", "({}?)", "f{}"] {
        assert!(same_length::parse(source).is_err(), "{source:?}");
    }
    // The document tree shows the node, as `#[adze::no_inline]` would.
    let document = same_length::parse_document("(f{})").unwrap();
    let mut todo = vec![document.tree().root()];
    let mut kinds = Vec::new();
    while let Some(node) = todo.pop() {
        kinds.extend(node.kind_name().map(str::to_owned));
        todo.extend((0..node.child_count()).filter_map(|index| node.child(index)));
    }
    assert!(kinds.iter().any(|kind| kind == "Call_Table"), "{kinds:?}");
}

#[adze::grammar("spanned_list")]
mod spanned_list {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Row {
        #[adze::delimited(#[adze::leaf(text = ",")] (), trailing = true)]
        pub words: adze::Spanned<Vec<Word>>,
        #[adze::leaf(text = ";")]
        _end: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct Word(#[adze::leaf(pattern = "[A-Z]", transform = |v| v.to_string())] pub String);

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " +")]
        _space: (),
    }
}

/// An absent suffix is recorded at the next token, behind the separator.
#[adze::grammar("spanned_list_of_optionals")]
mod spanned_list_of_optionals {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Row {
        #[adze::delimited(#[adze::leaf(text = ",")] (), trailing = true)]
        pub words: adze::Spanned<Vec<Word>>,
        #[adze::leaf(text = ";")]
        _end: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct Word {
        #[adze::leaf(text = "A")]
        _word: (),
        #[adze::leaf(text = "!")]
        pub loud: Option<()>,
    }

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " +")]
        _space: (),
    }
}

#[test]
fn a_final_separator_ends_a_list_after_an_absent_suffix() {
    for (source, loud, span) in [
        ("A  ;", &[false][..], (0, 1)),
        ("A ,  ;", &[false], (0, 3)),
        ("A,  ;", &[false], (0, 2)),
        ("A ! ,  ;", &[true], (0, 5)),
        ("A , A ! , A ,  ;", &[false, true, false], (0, 13)),
        ("A , A  ;", &[false, false], (0, 5)),
    ] {
        let document = spanned_list_of_optionals::parse_document(source).unwrap();
        for row in [
            spanned_list_of_optionals::parse(source).unwrap(),
            document.ast::<spanned_list_of_optionals::Row>().unwrap(),
        ] {
            let found: Vec<_> = row.words.value.iter().map(|w| w.loud.is_some()).collect();
            assert_eq!(found, loud, "{source:?}");
            assert_eq!(row.words.span, span, "{source:?}");
        }
    }
}

#[test]
fn a_list_ends_with_its_last_element_or_separator() {
    for (source, count, span) in [
        ("A;", 1, (0, 1)),
        ("A  ;", 1, (0, 1)),
        ("A,  ;", 1, (0, 2)),
        ("A , B  ;", 2, (0, 5)),
        (" A , B ,  ;", 2, (1, 8)),
    ] {
        let document = spanned_list::parse_document(source).unwrap();
        for row in [
            spanned_list::parse(source).unwrap(),
            document.ast::<spanned_list::Row>().unwrap(),
        ] {
            assert_eq!(row.words.value.len(), count, "{source:?}");
            assert_eq!(row.words.span, span, "{source:?}");
        }
    }
}

#[adze::grammar("unlabelled_lists")]
mod unlabelled_lists {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Item {
        Named {
            #[adze::leaf(text = "n")]
            name: (),
            #[adze::leaf(text = ";")]
            end: (),
        },
        Plain(
            #[adze::leaf(text = "p")] (),
            Vec<Word>,
            #[adze::leaf(text = ";")] (),
        ),
        Delimited(
            #[adze::leaf(text = "d")] (),
            #[adze::delimited(#[adze::leaf(text = ",")] ())] Vec<Word>,
            #[adze::leaf(text = ";")] (),
        ),
        Both(
            #[adze::leaf(text = "b")] (),
            #[adze::field("words")] Vec<Word>,
            #[adze::leaf(text = ":")] (),
            Vec<Word>,
            #[adze::leaf(text = ";")] (),
        ),
    }

    #[derive(Debug, PartialEq)]
    pub struct Word(#[adze::leaf(pattern = "[A-Z]", transform = |v| v.to_string())] pub String);

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " +")]
        _space: (),
    }
}

// The generated handle checks the fields of its node, also when the selected
// variant declares none.
#[test]
fn a_list_without_a_label_leaves_the_node_usable() {
    use unlabelled_lists::Item::{self, *};
    let words = |text: &str| {
        text.chars()
            .map(|letter| unlabelled_lists::Word(letter.into()))
            .collect::<Vec<_>>()
    };
    let named = Named { name: (), end: () };
    for (source, expected, labelled) in [
        ("n ;", named, 0),
        ("p ;", Plain((), words(""), ()), 0),
        ("p A ;", Plain((), words("A"), ()), 0),
        ("p A B ;", Plain((), words("AB"), ()), 0),
        ("d ;", Delimited((), words(""), ()), 0),
        ("d A ;", Delimited((), words("A"), ()), 0),
        ("d A , B ;", Delimited((), words("AB"), ()), 0),
        ("b : ;", Both((), words(""), (), words(""), ()), 0),
        ("b : A ;", Both((), words(""), (), words("A"), ()), 0),
        ("b A : ;", Both((), words("A"), (), words(""), ()), 1),
        (
            "b A B : C D ;",
            Both((), words("AB"), (), words("CD"), ()),
            2,
        ),
    ] {
        assert_eq!(unlabelled_lists::parse(source).unwrap(), expected);
        let document = unlabelled_lists::parse_document(source).unwrap();
        assert_eq!(document.ast::<Item>().unwrap(), expected, "{source}");
        let mut owner = document.tree().root();
        while owner.kind_name() != Some("Item") {
            owner = owner.child(0).unwrap();
        }
        assert_eq!(
            document.validate_fields_strict_at(owner.node_id()),
            Ok(()),
            "{source}"
        );
        let view = document
            .field_projection_view(owner.node_id(), &["words"])
            .unwrap();
        assert_eq!(view.nodes("words").count(), labelled, "{source}");
        assert!(
            unlabelled_lists::syntax::Item::cast(&document, owner.node_id()).is_some(),
            "{source}"
        );
    }
}

// The only field of each named variant may leave out a value.
#[adze::grammar("sole_optional")]
mod sole_optional {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Items {
        #[adze::leaf(text = "(")]
        _open: (),
        pub words: Words,
        #[adze::leaf(text = ")")]
        _close: (),
        pub mark: Mark,
        #[adze::leaf(text = ";")]
        _end: (),
        pub row: Row,
    }

    #[derive(Debug, PartialEq)]
    pub enum Words {
        None(#[adze::leaf(text = "-")] ()),
        Some {
            #[adze::leaf(pattern = "[a-z]", transform = |v| v.to_string())]
            words: Option<Vec<String>>,
        },
    }

    #[derive(Debug, PartialEq)]
    pub enum Mark {
        Loud(#[adze::leaf(text = "!")] ()),
        Maybe {
            #[adze::leaf(text = "?")]
            mark: Option<()>,
        },
    }

    #[derive(Debug, PartialEq)]
    pub enum Row {
        Empty(#[adze::leaf(text = "-")] ()),
        Cells {
            #[adze::repeat(non_empty = true)]
            #[adze::delimited(#[adze::leaf(text = ",")] ())]
            cells: Vec<Option<Cell>>,
        },
    }

    #[derive(Debug, PartialEq)]
    pub struct Cell(#[adze::leaf(pattern = "[0-9]", transform = |v| v.to_string())] pub String);
}

#[test]
fn the_only_named_field_of_a_variant_can_be_absent() {
    use sole_optional::{Cell, Items, Mark, Row, Words, parse, parse_document};
    let cell = |text: &str| Some(Cell(text.into()));
    for (source, words, mark, row) in [
        (
            "(ab)?;1,,2",
            &["a", "b"][..],
            Some(()),
            vec![cell("1"), None, cell("2")],
        ),
        ("(a);1", &["a"], None, vec![cell("1")]),
        ("();1,", &[], None, vec![cell("1"), None]),
    ] {
        let document = parse_document(source).unwrap();
        let items = parse(source).unwrap();
        assert_eq!(document.ast::<Items>().unwrap(), items, "{source}");
        let expected = words.iter().map(|word| word.to_string()).collect();
        let words = (!words.is_empty()).then_some(expected);
        assert_eq!(items.words, Words::Some { words }, "{source}");
        assert_eq!(items.mark, Mark::Maybe { mark }, "{source}");
        assert_eq!(items.row, Row::Cells { cells: row }, "{source}");
    }
    let items = parse("(-)!;-").unwrap();
    assert_eq!(items.words, Words::None(()));
    assert_eq!(items.mark, Mark::Loud(()));
    assert_eq!(items.row, Row::Empty(()));
}

// The one part of `Head` can be absent, and `Head` is a node either way. `Sum`
// has no level, so this grammar runs on the ambiguous parser with `glr`.
#[adze::grammar("nullable_child")]
mod nullable_child {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Row {
        #[adze::leaf(text = "<")]
        _open: (),
        pub head: Head,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub tail: Option<Tail>,
        #[adze::leaf(text = ">")]
        _close: (),
        pub sum: Sum,
    }

    #[derive(Debug, PartialEq)]
    pub enum Sum {
        One(#[adze::leaf(text = "x")] ()),
        Add(Box<Sum>, #[adze::leaf(text = "+")] (), Box<Sum>),
    }

    #[derive(Debug, PartialEq)]
    pub struct Head {
        #[adze::leaf(pattern = "[a-zλ]+", transform = |v| v.to_string())]
        pub word: Option<String>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Tail {
        #[adze::leaf(text = "!")]
        _mark: (),
        pub inner: Head,
    }

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " +")]
        _space: (),
    }
}

#[test]
fn a_child_whose_only_part_is_absent_can_be_cast() {
    use nullable_child::{Head, Row, parse, parse_document, syntax};
    for (source, head, tail) in [
        ("<:>x", None, None),
        ("<a:>x", Some("a"), None),
        ("< λb : > x + x", Some("λb"), None),
        ("<:!>x+x+x", None, Some(None)),
        ("<:!b>x", None, Some(Some("b"))),
        ("<a:!>x+x", Some("a"), Some(None)),
        ("<a:!a>x+x+x", Some("a"), Some(Some("a"))),
    ] {
        let row = parse(source).unwrap();
        let text = |head: &Head| head.word.clone();
        assert_eq!(text(&row.head).as_deref(), head, "{source}");
        let inner = row.tail.as_ref().map(|tail| text(&tail.inner));
        assert_eq!(inner.as_ref().map(|word| word.as_deref()), tail, "{source}");
        let document = parse_document(source).unwrap();
        assert_eq!(document.ast::<Row>().unwrap(), row, "{source}");

        let mut words = Vec::new();
        let (mut rows, mut tails) = (0, 0);
        let mut pending = vec![document.tree().root()];
        while let Some(node) = pending.pop() {
            let id = node.node_id();
            match node.kind_name() {
                Some("Head") => {
                    assert_eq!(document.validate_fields_strict_at(id), Ok(()), "{source}");
                    assert!(syntax::Head::cast(&document, id).is_some(), "{source}");
                    let view = document.field_projection_view(id, &["word"]).unwrap();
                    let found: Vec<_> = view
                        .nodes("word")
                        .map(|word| {
                            document
                                .tree()
                                .node(word.node_id())
                                .unwrap()
                                .utf8_text()
                                .unwrap()
                        })
                        .collect();
                    assert!(found.len() < 2, "{source}");
                    words.push(found.first().map(|word| word.to_string()));
                }
                Some("Tail") => {
                    assert!(syntax::Tail::cast(&document, id).is_some(), "{source}");
                    tails += 1;
                }
                Some("Row") => {
                    assert!(syntax::Row::cast(&document, id).is_some(), "{source}");
                    rows += 1;
                }
                _ => {}
            }
            let count = node.child_count();
            pending.extend((0..count).rev().filter_map(|index| node.child(index)));
        }
        assert_eq!((rows, tails), (1, usize::from(tail.is_some())), "{source}");
        let mut expected = vec![head.map(String::from)];
        expected.extend(tail.map(|word| word.map(String::from)));
        assert_eq!(words, expected, "{source}");
    }
    for source in ["", "<>x", "<a b:>x", "<a:b>x", "<:!", "<:>", "<@:>x"] {
        assert!(parse(source).is_err(), "{source}");
    }
}

// Each type holds one tuple field of tokens that may be absent or repeated.
#[adze::grammar("sole_token_fields")]
mod sole_token_fields {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Items {
        pub words: Words,
        #[adze::leaf(text = "(")]
        _open: (),
        pub mark: Mark,
        #[adze::leaf(text = ")")]
        _close: (),
        pub last: adze::Spanned<Last>,
        #[adze::leaf(text = "=")]
        _equals: (),
        pub sum: Sum,
    }

    #[derive(Debug, PartialEq)]
    pub struct Words(
        #[adze::leaf(pattern = "[a-z]", transform = |v| v.to_string())] pub Vec<String>,
    );

    #[derive(Debug, PartialEq)]
    pub enum Mark {
        Loud(#[adze::leaf(text = "!")] ()),
        #[adze::leaf(text = "?")]
        Maybe(Option<()>),
    }

    #[derive(Debug, PartialEq)]
    pub struct Last {
        pub mark: Dash,
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        #[adze::leaf(pattern = "[0-9]", try_transform = |v| v.parse::<u8>())]
        pub digits: Vec<u8>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Dash(#[adze::leaf(text = "-")] pub Option<()>);

    // No level decides how `x+x+x` groups, so `glr` runs the ambiguous parser.
    #[derive(Debug, PartialEq)]
    pub enum Sum {
        One(#[adze::leaf(text = "x")] ()),
        Add(Box<Sum>, #[adze::leaf(text = "+")] (), Box<Sum>),
    }

    #[adze::extra]
    struct Space(#[adze::leaf(pattern = " ")] ());
}

#[test]
fn a_sole_tuple_field_of_tokens_can_be_absent_or_repeated() {
    use sole_token_fields::{Dash, Items, Last, Mark, Sum, parse, parse_document};
    for (source, words, mark, dash, digits, span) in [
        ("(!)1=x", &[][..], Mark::Loud(()), None, &[1][..], (3, 4)),
        ("a()1  =x", &["a"], Mark::Maybe(None), None, &[1], (3, 4)),
        (
            "a b(?) -1 , 2  =x",
            &["a", "b"],
            Mark::Maybe(Some(())),
            Some(()),
            &[1, 2],
            (7, 13),
        ),
    ] {
        let document = parse_document(source).unwrap();
        for items in [parse(source).unwrap(), document.ast::<Items>().unwrap()] {
            assert_eq!(items.words.0, words, "{source}");
            assert_eq!(items.mark, mark, "{source}");
            let last = Last {
                mark: Dash(dash),
                digits: digits.to_vec(),
            };
            assert_eq!(items.last.value, last, "{source}");
            assert_eq!(items.last.span, span, "{source}");
            assert_eq!(items.sum, Sum::One(()), "{source}");
        }
    }
}
