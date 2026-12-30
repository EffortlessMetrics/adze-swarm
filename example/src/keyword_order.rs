//! These grammars read `name=value`, where the value is `true` or a name.
//! In the first two, `Ident` has a named field and takes its place in the token
//! order from its declaration. In the last two it is a tuple struct with one
//! pattern, which takes its place from the first type that uses it.

/// The keyword is declared first, so the value of `ready=true` is `True`.
#[adze::grammar("keyword_first")]
pub mod keyword_first {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Setting {
        pub name: Ident,
        #[adze::leaf(text = "=")]
        pub equals: (),
        pub value: Value,
    }

    #[derive(Debug, PartialEq)]
    pub enum Value {
        True(#[adze::leaf(text = "true")] ()),
        Name(Ident),
    }

    #[derive(Debug, PartialEq)]
    pub struct Ident {
        #[adze::word]
        #[adze::leaf(pattern = r"[a-z]+")]
        pub text: String,
    }
}

/// The name is declared first, so the value of `ready=true` is a name.
#[adze::grammar("name_first")]
pub mod name_first {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Setting {
        pub name: Ident,
        #[adze::leaf(text = "=")]
        pub equals: (),
        pub value: Value,
    }

    #[derive(Debug, PartialEq)]
    pub struct Ident {
        #[adze::word]
        #[adze::leaf(pattern = r"[a-z]+")]
        pub text: String,
    }

    #[derive(Debug, PartialEq)]
    pub enum Value {
        True(#[adze::leaf(text = "true")] ()),
        Name(Ident),
    }
}

/// `Setting` uses `Ident` before the keyword, so the value of `ready=true` is a
/// name although `Ident` is declared last.
#[adze::grammar("tuple_name")]
pub mod tuple_name {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Setting {
        pub name: Ident,
        #[adze::leaf(text = "=")]
        pub equals: (),
        pub value: Value,
    }

    #[derive(Debug, PartialEq)]
    pub enum Value {
        True(#[adze::leaf(text = "true")] ()),
        Name(Ident),
    }

    #[derive(Debug, PartialEq)]
    pub struct Ident(#[adze::leaf(pattern = r"[a-z]+")] pub String);
}

/// The keyword has its own type above every use of `Ident`, so the value of
/// `ready=true` is `True`.
#[adze::grammar("keyword_type")]
pub mod keyword_type {
    #[derive(Debug, PartialEq)]
    pub struct True(#[adze::leaf(text = "true")] ());

    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Setting {
        pub name: Ident,
        #[adze::leaf(text = "=")]
        pub equals: (),
        pub value: Value,
    }

    #[derive(Debug, PartialEq)]
    pub enum Value {
        True(True),
        Name(Ident),
    }

    #[derive(Debug, PartialEq)]
    pub struct Ident(#[adze::leaf(pattern = r"[a-z]+")] pub String);
}

#[cfg(test)]
mod tests {
    use super::{keyword_first, keyword_type, name_first, tuple_name};

    #[test]
    fn test_keyword_declared_before_the_name_wins() {
        let value = |source| keyword_first::parse(source).unwrap().value;
        assert_eq!(value("ready=true"), keyword_first::Value::True(()));
        assert!(matches!(value("ready=truest"),
            keyword_first::Value::Name(name) if name.text == "truest"));
    }

    #[test]
    fn test_name_declared_before_the_keyword_wins() {
        assert!(matches!(name_first::parse("ready=true").unwrap().value,
            name_first::Value::Name(name) if name.text == "true"));
    }

    #[test]
    fn test_tuple_name_takes_its_place_from_the_first_use() {
        assert!(matches!(tuple_name::parse("ready=true").unwrap().value,
            tuple_name::Value::Name(name) if name.0 == "true"));
    }

    #[test]
    fn test_keyword_type_above_every_use_of_the_name_wins() {
        let value = |source| keyword_type::parse(source).unwrap().value;
        assert!(matches!(value("ready=true"), keyword_type::Value::True(_)));
        assert!(matches!(value("ready=truest"),
            keyword_type::Value::Name(name) if name.0 == "truest"));
    }
}
