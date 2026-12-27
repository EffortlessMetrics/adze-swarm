//! Lexical context only for skipping the static prefix before module.exports.
//! A sloppy slash decision can either expose a declaration inside a literal
//! or swallow the real declaration. No preamble code is executed here.

/// What a matched delimiter leaves behind. Keep the role on its opener
/// so nested calls and comments cannot change an outer header or block.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Group {
    Value,
    Statement,
    ForBinding,
    Parameters { declaration: bool },
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Position {
    Statement,
    Operand,
    Value,
    Property,
    Control,
    For,
    AsyncStatement,
    Function { declaration: bool },
    Body { declaration: bool },
}

impl Position {
    pub(super) fn accepts_division(self) -> bool {
        matches!(self, Self::Value | Self::AsyncStatement)
    }

    pub(super) fn word(self, word: &str, enclosing: Option<&mut Group>) -> Self {
        use Position::*;
        match (self, word) {
            (Property, _) => Value,
            // A function name is optional. Its parameter list carries
            // declaration vs expression across nested default arguments.
            (Function { .. }, _) => self,
            (For, "await") => For,
            (Statement, "async") => AsyncStatement,
            (_, "function") => Function {
                declaration: matches!(self, Statement | AsyncStatement),
            },
            (_, "for") => For,
            (_, "if" | "while" | "with" | "switch" | "catch") => Control,
            (_, "else" | "do" | "try" | "finally") => Statement,
            // Only the first separator at the top level of a for header
            // can be contextual 'of'. A binding can itself be named 'of'.
            (_, "of" | "in")
                if self.accepts_division()
                    && let Some(group @ Group::ForBinding) = enclosing =>
            {
                *group = Group::Statement;
                Operand
            }
            (
                _,
                "return" | "throw" | "case" | "yield" | "typeof" | "void" | "delete" | "in"
                | "instanceof" | "new" | "await" | "const" | "let" | "var",
            ) => Operand,
            _ => Value,
        }
    }

    pub(super) fn open(&mut self, ch: char) -> Group {
        use Position::*;
        let group = match (ch, *self) {
            ('(', For) => Group::ForBinding,
            ('(', Control) => Group::Statement,
            ('(', Function { declaration }) => Group::Parameters { declaration },
            ('{', Statement | Control | Body { declaration: true }) => Group::Statement,
            _ => Group::Value,
        };
        *self = if ch == '{' && (group == Group::Statement || matches!(*self, Body { .. })) {
            Statement
        } else {
            Operand
        };
        group
    }

    pub(super) fn close(group: Group) -> Self {
        match group {
            Group::Value => Self::Value,
            Group::Statement | Group::ForBinding => Self::Statement,
            Group::Parameters { declaration } => Self::Body { declaration },
        }
    }

    pub(super) fn punctuation(
        self,
        ch: char,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        enclosing: Option<&mut Group>,
    ) -> Self {
        use Position::*;
        match ch {
            '.' => Property,
            ';' => {
                if let Some(group @ Group::ForBinding) = enclosing {
                    *group = Group::Statement;
                }
                Statement
            }
            '*' if matches!(self, Function { .. }) => self,
            '=' if chars.next_if(|(_, next)| *next == '>').is_some() => Body { declaration: false },
            // Consume ++ or -- as one token. A postfix update remains a
            // value. A unary update or single binary operator needs an operand.
            '+' | '-'
                if chars.next_if(|(_, next)| *next == ch).is_some() && self.accepts_division() =>
            {
                Value
            }
            c if c.is_ascii_digit() => Value,
            _ => Operand,
        }
    }
}
