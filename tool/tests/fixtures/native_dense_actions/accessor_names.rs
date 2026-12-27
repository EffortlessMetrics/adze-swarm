// Typed accessors for fields named like keywords or like constructors.
#[adze::grammar("accessor_names")]
mod accessor_names {
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Row {
        #[adze::field("async")]
        #[adze::leaf(pattern = "[0-9]+", transform = |v| v.to_string())]
        pub first: String,
        #[adze::field("cast")]
        #[adze::leaf(text = "+")]
        pub second: (),
        #[adze::field("try_cast")]
        #[adze::leaf(text = "-")]
        pub third: (),
        #[adze::field("gen")]
        #[adze::leaf(text = "!")]
        pub fourth: (),
        #[adze::field("type")]
        #[adze::leaf(text = "?")]
        pub fifth: (),
    }
}

#[test]
fn keyword_and_constructor_fields_have_typed_accessors() {
    use adze::document::SyntaxNode;
    let document = accessor_names::parse_document("12+-!?").unwrap();
    let mut owner = document.tree().root();
    while owner.kind_name() != Some("Row") {
        owner = owner.child(0).unwrap();
    }
    let row = accessor_names::syntax::Row::cast(&document, owner.node_id()).unwrap();
    let selected = [
        ("async", row.async_1().unwrap().node_id()),
        ("cast", row.cast_1().unwrap().node_id()),
        ("try_cast", row.try_cast_1().unwrap().node_id()),
        ("gen", row.gen_1().unwrap().node_id()),
        ("type", row.type_().unwrap().node_id()),
    ];
    for ((name, id), text) in selected.into_iter().zip(["12", "+", "-", "!", "?"]) {
        // The field keeps the name the grammar gave it.
        let child = owner
            .child_edges()
            .find(|edge| edge.field_name() == Some(name))
            .and_then(|edge| edge.child())
            .unwrap();
        assert_eq!(child.node_id(), id, "{name}");
        assert_eq!(child.utf8_text().unwrap(), text, "{name}");
    }
}
