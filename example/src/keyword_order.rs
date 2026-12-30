//! Both grammars read `name=value`, where the value is `true` or a name.
//! They differ only in whether `Ident` is declared before or after `Value`.

/// The keyword is declared first, so the value of `ready=true` is `True`.
#[adze::grammar("keyword_first")]
pub mod keyword_first {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Setting {
        pub name: Ident,
        #[adze::leaf(text = "=")]
        _equals: (),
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
        _equals: (),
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

#[cfg(test)]
mod tests {
    use super::{keyword_first, name_first};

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
}
