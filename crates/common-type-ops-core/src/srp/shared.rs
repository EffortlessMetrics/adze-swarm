use syn::ext::IdentExt;
use syn::{GenericArgument, PathArguments, Type, TypePath};

/// The container name to compare. `r#Vec` and `Vec` are the same type.
pub(super) fn plain_name(segment: &syn::PathSegment) -> String {
    segment.ident.unraw().to_string()
}

pub(super) fn last_segment(ty: &Type) -> Option<&syn::PathSegment> {
    match ty {
        Type::Path(TypePath { path, .. }) => path.segments.last(),
        _ => None,
    }
}

pub(super) fn last_segment_mut(ty: &mut Type) -> Option<&mut syn::PathSegment> {
    match ty {
        Type::Path(TypePath { path, .. }) => path.segments.last_mut(),
        _ => None,
    }
}

/// The first angle-bracketed argument, when it is a type.
///
/// Rust also parses `Vec<>`, `Vec<'a>` and `Vec<0>`. Those name no inner type,
/// so callers keep the outer type and can report where it was written.
pub(super) fn first_generic_type(arguments: &PathArguments) -> Option<Type> {
    let PathArguments::AngleBracketed(angle) = arguments else {
        return None;
    };
    match angle.args.first()? {
        GenericArgument::Type(inner) => Some(inner.clone()),
        _ => None,
    }
}
