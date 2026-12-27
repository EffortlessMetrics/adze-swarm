//! Small grammars built for both parsers, and the inputs to compare.
//!
//! `build.rs` turns each one into an Adze parser and an upstream C parser.
//! `lib.rs` also lists every derivation from these rules by itself.

/// A right-hand side: symbols with an optional field name. A name with rules
/// is a node. Any other name is a literal token of one byte.
pub struct Production {
    pub rhs: &'static [(&'static str, Option<&'static str>)],
    /// Static level and left associativity.
    pub level: Option<i16>,
}

pub struct Spec {
    pub name: &'static str,
    pub rules: &'static [(&'static str, &'static [Production])],
    pub inputs: &'static [&'static str],
}

impl Spec {
    pub fn productions(&self, name: &str) -> Option<&'static [Production]> {
        self.rules
            .iter()
            .find(|(owner, _)| *owner == name)
            .map(|(_, productions)| *productions)
    }
}

const fn plain(rhs: &'static [(&'static str, Option<&'static str>)]) -> Production {
    Production { rhs, level: None }
}

const fn left(rhs: &'static [(&'static str, Option<&'static str>)], level: i16) -> Production {
    Production {
        rhs,
        level: Some(level),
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
