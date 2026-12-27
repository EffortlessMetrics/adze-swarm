//! Shared type-shape helpers for macro and tool syntax handling.
//!
//! The crate owns the narrow transformations that inspect container types and
//! wrap leaf values without depending on a parser/runtime owner.

mod srp;

pub use srp::extract::try_extract_inner_type;
pub use srp::filter::filter_inner_type;
pub use srp::wrap::wrap_leaf_type;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use syn::{Type, parse_quote};

    fn skip_set(items: &[&'static str]) -> HashSet<&'static str> {
        items.iter().copied().collect()
    }

    fn type_to_string(ty: &Type) -> String {
        quote::ToTokens::to_token_stream(ty).to_string()
    }

    #[test]
    fn try_extract_inner_type_matches_last_segment_of_qualified_path() {
        let ty: Type = parse_quote!(std::vec::Vec<u32>);

        let (inner, extracted) = try_extract_inner_type(&ty, "Vec", &skip_set(&[]));

        assert!(extracted);
        assert_eq!(type_to_string(&inner), "u32");
    }

    #[test]
    fn try_extract_inner_type_extracts_first_type_argument_only() {
        let ty: Type = parse_quote!(std::collections::HashMap<String, usize>);

        let (inner, extracted) = try_extract_inner_type(&ty, "HashMap", &skip_set(&[]));

        assert!(extracted);
        assert_eq!(type_to_string(&inner), "String");
    }

    #[test]
    fn try_extract_inner_type_does_not_search_through_non_skipped_container() {
        let ty: Type = parse_quote!(Box<Result<Vec<u8>, Error>>);

        let (out, extracted) = try_extract_inner_type(&ty, "Vec", &skip_set(&["Box"]));

        assert!(!extracted);
        assert_eq!(
            type_to_string(&out),
            "Box < Result < Vec < u8 > , Error > >"
        );
    }

    #[test]
    fn try_extract_inner_type_finds_target_through_qualified_skipped_wrapper() {
        let ty: Type = parse_quote!(std::sync::Arc<std::boxed::Box<Vec<i64>>>);

        let (inner, extracted) = try_extract_inner_type(&ty, "Vec", &skip_set(&["Arc", "Box"]));

        assert!(extracted);
        assert_eq!(type_to_string(&inner), "i64");
    }

    #[test]
    fn try_extract_inner_type_returns_original_when_target_has_no_angle_arguments() {
        let ty: Type = parse_quote!(Vec);

        let (out, extracted) = try_extract_inner_type(&ty, "Vec", &skip_set(&[]));

        assert!(!extracted);
        assert_eq!(type_to_string(&out), "Vec");
    }

    #[test]
    fn try_extract_inner_type_keeps_matching_container_without_an_inner_type() {
        for ty in [
            parse_quote!(Vec<'a>),
            parse_quote!(Vec),
            parse_quote!(Vec<0>),
        ] {
            let ty: Type = ty;
            assert_eq!(
                try_extract_inner_type(&ty, "Vec", &skip_set(&[])),
                (ty, false)
            );
        }
    }

    #[test]
    fn try_extract_inner_type_keeps_skipped_container_without_an_inner_type() {
        let ty: Type = parse_quote!(Box<'a>);

        assert_eq!(
            try_extract_inner_type(&ty, "Vec", &skip_set(&["Box"])),
            (ty, false)
        );
    }

    #[test]
    fn filter_inner_type_removes_only_contiguous_skipped_outer_wrappers() {
        let ty: Type = parse_quote!(Arc<Result<Box<u8>, Error>>);

        let out = filter_inner_type(&ty, &skip_set(&["Arc", "Box"]));

        assert_eq!(type_to_string(&out), "Result < Box < u8 > , Error >");
    }

    #[test]
    fn filter_inner_type_leaves_non_path_types_unchanged() {
        let ty: Type = parse_quote!((String, u8));

        let out = filter_inner_type(&ty, &skip_set(&["Arc", "Box"]));

        assert_eq!(type_to_string(&out), "(String , u8)");
    }

    #[test]
    fn filter_inner_type_handles_qualified_skipped_wrappers() {
        let ty: Type = parse_quote!(std::sync::Arc<std::boxed::Box<String>>);

        let out = filter_inner_type(&ty, &skip_set(&["Arc", "Box"]));

        assert_eq!(type_to_string(&out), "String");
    }

    #[test]
    fn filter_inner_type_keeps_skipped_container_without_an_inner_type() {
        let ty: Type = parse_quote!(Box<'a>);

        assert_eq!(filter_inner_type(&ty, &skip_set(&["Box"])), ty);
    }

    #[test]
    fn wrap_leaf_type_wraps_plain_type() {
        let ty: Type = parse_quote!(String);

        let out = wrap_leaf_type(&ty, &skip_set(&["Option", "Vec"]));

        assert_eq!(type_to_string(&out), "adze :: WithLeaf < String >");
    }

    #[test]
    fn wrap_leaf_type_wraps_nested_inside_skipped_containers() {
        let ty: Type = parse_quote!(Option<Vec<u8>>);

        let out = wrap_leaf_type(&ty, &skip_set(&["Option", "Vec"]));

        assert_eq!(
            type_to_string(&out),
            "Option < Vec < adze :: WithLeaf < u8 > > >"
        );
    }

    #[test]
    fn wrap_leaf_type_supports_qualified_skipped_containers() {
        let ty: Type = parse_quote!(std::option::Option<std::vec::Vec<String>>);

        let out = wrap_leaf_type(&ty, &skip_set(&["Option", "Vec"]));

        assert_eq!(
            type_to_string(&out),
            "std :: option :: Option < std :: vec :: Vec < adze :: WithLeaf < String > > >"
        );
    }

    #[test]
    fn wrap_leaf_type_leaves_non_skipped_outer_container_and_wraps_whole_type() {
        let ty: Type = parse_quote!(Result<u8, Error>);

        let out = wrap_leaf_type(&ty, &skip_set(&["Option", "Vec"]));

        assert_eq!(
            type_to_string(&out),
            "adze :: WithLeaf < Result < u8 , Error > >"
        );
    }

    #[test]
    fn raw_container_names_match_plain_ones() {
        let boxes = skip_set(&["Box"]);
        let item: Type = parse_quote!(Item);
        let raw: Type = parse_quote!(r#Box<r#Vec<Item>>);
        assert_eq!(try_extract_inner_type(&raw, "Vec", &boxes), (item, true));

        let list: Type = parse_quote!(r#Vec<Item>);
        assert_eq!(filter_inner_type(&raw, &boxes), list);

        let wrapped: Type = parse_quote!(r#Box<adze::WithLeaf<r#Vec<Item>>>);
        assert_eq!(wrap_leaf_type(&raw, &boxes), wrapped);

        // Only the container is unescaped. A user's own type keeps its name.
        let own: Type = parse_quote!(r#type<Item>);
        assert_eq!(filter_inner_type(&own, &boxes), own);
    }
}
