use super::AbiLanguageBuilder;
use adze_ir::Rule;
use proc_macro2::TokenStream;
use quote::quote;

impl<'a> AbiLanguageBuilder<'a> {
    /// Generate field names with lexicographic ordering
    pub(super) fn generate_field_names(&self) -> (Vec<TokenStream>, Vec<TokenStream>) {
        let mut names = Vec::new();
        let mut name_idents = Vec::new();

        // Fields must be in lexicographic order
        let mut fields: Vec<_> = self.grammar.fields.iter().collect();
        fields.sort_by_key(|(_, name)| name.as_str());

        for (i, (_id, name)) in fields.iter().enumerate() {
            let ident = quote::format_ident!("FIELD_NAME_{}", i);
            let name_bytes = format!("{}\0", name).into_bytes();
            names.push(quote! {
                static #ident: &[u8] = &[#(#name_bytes),*];
            });
            name_idents.push(ident);
        }

        let ptrs = name_idents
            .iter()
            .map(|ident| {
                quote! { SyncPtr::new(#ident.as_ptr()) }
            })
            .collect();

        (names, ptrs)
    }
    pub(super) fn field_name_indices_by_field_id(&self) -> std::collections::BTreeMap<u16, u16> {
        let mut fields: Vec<_> = self.grammar.fields.iter().collect();
        fields.sort_by_key(|(_, name)| name.as_str());
        // FieldId is a u16 key, so the map cannot contain more distinct
        // entries than this iterator can number.
        fields
            .into_iter()
            .zip(0..=u16::MAX)
            .map(|((field_id, _), index)| (field_id.0, index))
            .collect()
    }
    /// Generate field maps
    pub(super) fn generate_field_maps(
        &self,
    ) -> crate::Result<(Vec<TokenStream>, Vec<TokenStream>)> {
        let production_id_count = self.calculate_counts().production_id_count as usize;
        let mut field_map_slices = vec![quote! { 0u16 }; production_id_count * 2];
        let mut field_map_entries = Vec::new();
        let field_name_indices = self.field_name_indices_by_field_id();

        // Group rules by production ID
        let mut rules_by_production: std::collections::BTreeMap<u16, Vec<&Rule>> =
            std::collections::BTreeMap::new();
        for (_, rules) in &self.grammar.rules {
            for rule in rules {
                rules_by_production
                    .entry(rule.production_id.0)
                    .or_default()
                    .push(rule);
            }
        }

        // Build field map entries for each production
        for (production_id, rules) in rules_by_production {
            // Rows store a start and a length in entries, not a word offset
            // or end position. The last row can extend past entry 65,535.
            // One production slot gets one row, even when several syntax
            // rules share it. An alias row must fit every sharing owner.
            let Some((first, others)) = rules.split_first() else {
                continue;
            };
            let alias = self.grammar.alias_sequences.get(&first.production_id);
            if others.iter().any(|rule| rule.fields != first.fields)
                || (!others.is_empty()
                    && alias.is_some_and(|row| {
                        rules.iter().any(|rule| rule.rhs.len() != row.aliases.len())
                    }))
            {
                return Err(crate::TableGenError::InvalidTable(format!(
                    "grammar '{}' production {production_id} is shared by rules with conflicting field/alias metadata",
                    self.grammar.name,
                )));
            }
            let length = first.fields.len();
            if length == 0 {
                continue;
            }
            let checked_word = |what: &str, value: usize| {
                u16::try_from(value).map_err(|_| crate::TableGenError::InvalidTable(format!(
                    "grammar '{}' production {production_id} has field-map {what} {value}, which exceeds the generated ABI limit (maximum {})",
                    self.grammar.name, u16::MAX
                )))
            };
            let start_index = checked_word("offset", field_map_entries.len() / 2)?;
            let entry_count = checked_word("length", length)?;

            // A shared field must name an existing child in every rule.
            let width = rules.iter().try_fold(u8::MAX, |width, rule| {
                self.checked_rhs_len(rule).map(|size| width.min(size))
            })?;
            for (field_id, position) in &first.fields {
                let field_id_val = field_name_indices.get(&field_id.0).copied().ok_or_else(
                    || {
                        crate::TableGenError::InvalidTable(format!(
                            "grammar '{}' production {production_id} refers to undeclared field {}",
                            self.grammar.name, field_id.0
                        ))
                    },
                )?;
                let child_index = u8::try_from(*position).map_err(|_| {
                        crate::TableGenError::InvalidTable(format!(
                            "grammar '{}' production {production_id} has field {} at child position {position}, which exceeds the generated ABI limit (maximum {})",
                            self.grammar.name, field_id.0, u8::MAX
                        ))
                    })?;
                if child_index >= width {
                    return Err(crate::TableGenError::InvalidTable(format!(
                        "grammar '{}' production {production_id} has field {} at child position {position} outside the production width {width}",
                        self.grammar.name, field_id.0
                    )));
                }
                // TSFieldMapEntry stores a field ID followed by the child
                // index in the low byte and a zero inherited flag above it.
                let child_word = u16::from(child_index);
                field_map_entries.push(quote! { #field_id_val });
                field_map_entries.push(quote! { #child_word });
            }

            let slice_offset = usize::from(production_id) * 2;
            field_map_slices[slice_offset] = quote! { #start_index };
            field_map_slices[slice_offset + 1] = quote! { #entry_count };
        }
        if field_map_entries.is_empty() {
            field_map_entries.push(quote! { 0u16 });
        }

        Ok((field_map_slices, field_map_entries))
    }
}
