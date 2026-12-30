//! Small grammars built for both parsers, and the inputs to compare.
//!
//! `build.rs` turns each one into an Adze parser and an upstream C parser.
//! `lib.rs` also lists every derivation from these rules by itself.

/// A right-hand side: symbols with an optional field name. A name with rules
/// is a node. Any other name is a literal token of one byte. In an imported
/// grammar, `=name` in place of a field gives the symbol that alias.
pub struct Production {
    pub rhs: &'static [(&'static str, Option<&'static str>)],
    /// Static level and left associativity.
    pub level: Option<i16>,
    /// Points for each use in a tree (`prec_dynamic`). The highest total wins.
    pub score: Option<i16>,
}

pub struct Spec {
    pub name: &'static str,
    pub rules: &'static [(&'static str, &'static [Production])],
    /// A `#` is a comment, which only the imported grammars have.
    pub inputs: &'static [&'static str],
}

impl Spec {
    pub fn has_comments(&self) -> bool {
        self.inputs.iter().any(|input| input.contains('#'))
    }

    pub fn productions(&self, name: &str) -> Option<&'static [Production]> {
        self.rules
            .iter()
            .find(|(owner, _)| *owner == name)
            .map(|(_, productions)| *productions)
    }
}

const fn plain(rhs: &'static [(&'static str, Option<&'static str>)]) -> Production {
    Production {
        rhs,
        level: None,
        score: None,
    }
}

const fn left(rhs: &'static [(&'static str, Option<&'static str>)], level: i16) -> Production {
    Production {
        rhs,
        level: Some(level),
        score: None,
    }
}

const fn scored(rhs: &'static [(&'static str, Option<&'static str>)], score: i16) -> Production {
    Production {
        rhs,
        level: None,
        score: Some(score),
    }
}

const LEFT: Option<&str> = Some("left");
const RIGHT: Option<&str> = Some("right");

pub const SPECS: &[Spec] = &[
    // One operator without a level.
    Spec {
        name: "sum",
        rules: &[
            ("source_file", &[plain(&[("sum", None)])]),
            (
                "sum",
                &[
                    plain(&[("sum", LEFT), ("+", None), ("sum", RIGHT)]),
                    plain(&[("n", None)]),
                ],
            ),
        ],
        inputs: &["n", "n+n", "n+n+n", "n+n+n+n", "n+n+n+n+n"],
    },
    // Two operators without levels.
    Spec {
        name: "mixed",
        rules: &[
            ("source_file", &[plain(&[("expr", None)])]),
            (
                "expr",
                &[
                    plain(&[("expr", LEFT), ("+", None), ("expr", RIGHT)]),
                    plain(&[("expr", LEFT), ("*", None), ("expr", RIGHT)]),
                    plain(&[("n", None)]),
                ],
            ),
        ],
        inputs: &["n+n", "n*n", "n+n*n", "n*n+n", "n*n+n*n"],
    },
    // A prefix operator that is also a binary one.
    Spec {
        name: "minus",
        rules: &[
            ("source_file", &[plain(&[("expr", None)])]),
            (
                "expr",
                &[
                    plain(&[("-", None), ("expr", RIGHT)]),
                    plain(&[("expr", LEFT), ("-", None), ("expr", RIGHT)]),
                    plain(&[("n", None)]),
                ],
            ),
        ],
        inputs: &["-n", "--n", "n-n", "n--n", "-n-n", "-n-n-n"],
    },
    // `i` is an `if` head, `e` is `else`.
    Spec {
        name: "dangling",
        rules: &[
            ("source_file", &[plain(&[("stmt", None)])]),
            (
                "stmt",
                &[
                    plain(&[("i", None), ("stmt", Some("then"))]),
                    plain(&[
                        ("i", None),
                        ("stmt", Some("then")),
                        ("e", None),
                        ("stmt", Some("other")),
                    ]),
                    plain(&[("x", None)]),
                ],
            ),
        ],
        inputs: &["ix", "ixex", "iix", "iixex", "iiixex", "iixexex"],
    },
    // Two rules reduce the same token.
    Spec {
        name: "reduction",
        rules: &[
            (
                "source_file",
                &[plain(&[("early", None)]), plain(&[("late", None)])],
            ),
            ("early", &[plain(&[("x", None)])]),
            ("late", &[plain(&[("x", None)]), plain(&[("y", None)])]),
        ],
        inputs: &["x", "y"],
    },
    // Neighbours join without an operator.
    Spec {
        name: "join",
        rules: &[
            ("source_file", &[plain(&[("word", None)])]),
            (
                "word",
                &[
                    plain(&[("word", None), ("word", None)]),
                    plain(&[("a", None)]),
                ],
            ),
        ],
        inputs: &["a", "aa", "aaa", "aaaa"],
    },
    // Declared levels leave one tree, so both parsers must agree.
    Spec {
        name: "ranked",
        rules: &[
            ("source_file", &[plain(&[("expr", None)])]),
            (
                "expr",
                &[
                    left(&[("expr", LEFT), ("+", None), ("expr", RIGHT)], 1),
                    left(&[("expr", LEFT), ("*", None), ("expr", RIGHT)], 2),
                    plain(&[("n", None)]),
                ],
            ),
        ],
        inputs: &["n", "n+n+n", "n*n*n", "n+n*n", "n*n+n", "n+n*n+n"],
    },
    // A pair scores. The input without a single best total stays tied.
    Spec {
        name: "scored",
        rules: &[
            ("source_file", &[plain(&[("word", None)])]),
            (
                "word",
                &[
                    plain(&[("word", None), ("word", None)]),
                    scored(&[("a", None), ("a", None)], 1),
                    plain(&[("a", None)]),
                ],
            ),
        ],
        inputs: &["a", "aa", "aaa", "aaaa"],
    },
    // Without the penalty, both parsers take the first rule.
    Spec {
        name: "penalty",
        rules: &[
            (
                "source_file",
                &[plain(&[("early", None)]), plain(&[("late", None)])],
            ),
            ("early", &[scored(&[("x", None)], -1)]),
            ("late", &[plain(&[("x", None)]), plain(&[("y", None)])]),
        ],
        inputs: &["x", "y"],
    },
    // Rows of siblings for queries. The brackets add a nested node.
    Spec {
        name: "row",
        rules: &[
            ("source_file", &[plain(&[("row", None)])]),
            (
                "row",
                &[
                    plain(&[("p", None), ("p", None), ("p", None)]),
                    plain(&[("p", None), ("q", None), ("p", None), ("q", None)]),
                    plain(&[
                        ("p", None),
                        (",", None),
                        ("p", None),
                        (",", None),
                        ("q", None),
                    ]),
                    plain(&[
                        ("p", LEFT),
                        ("p", None),
                        ("q", RIGHT),
                        ("p", None),
                        ("p", None),
                    ]),
                    plain(&[("p", None), ("q", None)]),
                    plain(&[("q", None), ("p", None), ("q", None), ("p", None)]),
                    plain(&[("q", None), ("q", None)]),
                ],
            ),
            ("p", &[plain(&[("a", None)])]),
            (
                "q",
                &[
                    plain(&[("b", None)]),
                    plain(&[("[", None), ("p", None), ("p", None), ("]", None)]),
                ],
            ),
        ],
        inputs: &[
            "aaa", "ab", "abab", "a[aa]ab", "a,a,b", "a,a,[aa]", "aabaa", "aa[aa]aa", "b[aa]",
            "[aa][aa]", "baba", "[aa]aba",
        ],
    },
];

/// More grammars for the imported parsers, whose ties follow Tree-sitter.
/// Each has a tie that no order on finished trees gets right.
pub const IMPORTED: &[Spec] = &[
    // As in C, `(x)(x)` is a cast or a call. Tree-sitter takes the call.
    Spec {
        name: "cast",
        rules: &[
            ("source_file", &[plain(&[("expr", None), (";", None)])]),
            (
                "expr",
                &[
                    plain(&[("call", None)]),
                    plain(&[("cast", None)]),
                    plain(&[("group", None)]),
                    plain(&[("x", None)]),
                ],
            ),
            ("call", &[plain(&[("expr", None), ("group", None)])]),
            (
                "cast",
                &[plain(&[
                    ("(", None),
                    ("type", None),
                    (")", None),
                    ("expr", None),
                ])],
            ),
            (
                "group",
                &[plain(&[("(", None), ("expr", None), (")", None)])],
            ),
            ("type", &[plain(&[("x", None)])]),
        ],
        inputs: &["(x)(x);", "x(x);", "(x)x;", "(x)(x)(x);", "(x)((x)(x));"],
    },
    // Tree-sitter has one state after both rules of `n2`, so stacks join there.
    Spec {
        name: "twin",
        rules: &[
            ("source_file", &[plain(&[("n0", None), ("e", None)])]),
            (
                "n0",
                &[
                    plain(&[("b", None), ("b", None)]),
                    plain(&[("n2", None)]),
                    plain(&[("b", None)]),
                ],
            ),
            (
                "n1",
                &[
                    plain(&[("n0", None), ("a", None), ("n2", None)]),
                    plain(&[("b", None), ("n2", None)]),
                    plain(&[("a", None), ("n0", None), ("n3", None)]),
                    plain(&[("a", None), ("a", None)]),
                ],
            ),
            (
                "n2",
                &[
                    plain(&[("n2", None), ("n1", None)]),
                    plain(&[("n0", None), ("a", None)]),
                    plain(&[("a", None), ("b", None)]),
                ],
            ),
            (
                "n3",
                &[
                    plain(&[("a", None), ("n3", None)]),
                    plain(&[("a", None), ("a", None)]),
                ],
            ),
        ],
        inputs: &["abaae", "baaae", "baae"],
    },
    // Shorter reductions come first, whatever the order of the rules.
    Spec {
        name: "lengths",
        rules: &[
            ("source_file", &[plain(&[("n0", None), ("e", None)])]),
            (
                "n0",
                &[
                    plain(&[("n1", None), ("a", None), ("a", None)]),
                    plain(&[("c", None), ("c", None), ("n2", None)]),
                    plain(&[("n1", None), ("n1", None)]),
                    plain(&[("a", None), ("b", None)]),
                ],
            ),
            (
                "n1",
                &[
                    plain(&[("n0", None), ("b", None), ("d", None)]),
                    plain(&[("a", None)]),
                    plain(&[("a", None), ("n1", None)]),
                ],
            ),
            (
                "n2",
                &[
                    plain(&[("c", None), ("n1", None), ("b", None)]),
                    plain(&[("n1", None), ("b", None), ("a", None)]),
                    plain(&[("c", None), ("c", None)]),
                ],
            ),
        ],
        inputs: &["aaae", "aaaae", "aae"],
    },
    // A state that a token leads back to is still shared.
    Spec {
        name: "again",
        rules: &[
            ("source_file", &[plain(&[("n0", None), ("e", None)])]),
            (
                "n0",
                &[
                    plain(&[("b", None), ("n0", None), ("n0", None)]),
                    plain(&[("n0", None), ("b", None), ("n0", None)]),
                    plain(&[("b", None)]),
                ],
            ),
        ],
        inputs: &["bbbe", "bbbbbe", "bbbbbbbe"],
    },
    // Readings with different numbers of children join on a later token.
    Spec {
        name: "sizes",
        rules: &[
            ("source_file", &[plain(&[("n0", None), ("e", None)])]),
            (
                "n0",
                &[
                    plain(&[("n1", None), ("a", None)]),
                    plain(&[("b", None)]),
                    plain(&[("b", None), ("n0", None)]),
                ],
            ),
            (
                "n1",
                &[
                    plain(&[("a", None), ("a", None), ("a", None)]),
                    plain(&[("a", None), ("n0", None), ("n0", None)]),
                ],
            ),
        ],
        inputs: &["abbbae", "abbbbae", "babbbbae", "abbaaaaae"],
    },
    // A comment is a child too. It ends up in one reading's inner node and in
    // the other one's outer node, and the smaller outer node wins.
    Spec {
        name: "comments",
        rules: &[
            ("source_file", &[plain(&[("sum", None)])]),
            (
                "sum",
                &[
                    plain(&[("sum", LEFT), ("+", None), ("sum", RIGHT)]),
                    plain(&[("n", None)]),
                ],
            ),
        ],
        inputs: &[
            "n+n+n",
            "n+n#+n",
            "n+#n+n",
            "n#+n+n",
            "n+n+#n",
            "#n+n+n#",
            "n+n##+n#+n",
            "n+n#+n+n",
        ],
    },
    // Two rules over the same children differ in a field or an alias only.
    // The last rule has an alias where another node has a comment.
    Spec {
        name: "labels",
        rules: &[
            ("source_file", &[plain(&[("pair", None)])]),
            (
                "pair",
                &[
                    plain(&[("first", Some("mark")), ("second", None)]),
                    plain(&[("first", None), ("second", Some("mark"))]),
                    plain(&[("second", Some("=late")), ("first", None)]),
                    plain(&[("second", Some("=early")), ("first", None)]),
                    plain(&[("second", None), ("first", Some("=late"))]),
                    plain(&[("first", None), ("first", Some("=late")), ("second", None)]),
                ],
            ),
            ("first", &[plain(&[("a", None)])]),
            ("second", &[plain(&[("b", None)])]),
        ],
        inputs: &["ab", "a#b", "ba", "b#a", "aab"],
    },
    // `late` and `c` never appear without an alias. Tree-sitter takes their
    // most frequent alias as their own name, and it no longer counts in a tie.
    Spec {
        name: "names",
        rules: &[
            ("source_file", &[plain(&[("pair", None)])]),
            (
                "pair",
                &[
                    plain(&[("b", None), ("early", None)]),
                    plain(&[("b", None), ("late", Some("=always"))]),
                    plain(&[("c", Some("=zeta")), ("a", Some("mark"))]),
                    plain(&[("c", Some("=alpha")), ("a", None)]),
                ],
            ),
            ("early", &[plain(&[("a", None)])]),
            ("late", &[plain(&[("a", Some("mark"))])]),
        ],
        inputs: &["ba", "ca"],
    },
];
