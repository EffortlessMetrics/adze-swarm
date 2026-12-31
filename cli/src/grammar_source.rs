//! Load the CLI's Rust input once. Analysis, generation and Markdown must
//! agree on the modules and the files that no output may replace.
use crate::nesting;
use adze_tool::pure_rust_builder::{BuildOptions, BuildResult, build_parser_from_expanded_file};
use anyhow::{Context, Result, anyhow, bail, ensure};
use proc_macro2::Span;
use std::path::{Path, PathBuf};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::visit_mut::{self, VisitMut};
use syn::{Attribute, Item, ItemMod};
use unicode_normalization::UnicodeNormalization;

mod attributes;

pub(super) fn syntax_error(path: &Path, text: &str, error: &syn::Error) -> anyhow::Error {
    let start = error.span().start();
    // An unexpected EOF can have a call-site span (1:1) instead of a token.
    let (line, column) = if error.span().source_text().is_none()
        && error.to_string().contains("unexpected end of input")
    {
        let end = text.strip_prefix('\u{feff}').unwrap_or(text).trim_end();
        (
            end.bytes().filter(|b| *b == b'\n').count() + 1,
            end.rsplit('\n').next().unwrap_or_default().chars().count() + 1,
        )
    } else {
        (start.line, start.column + 1)
    };
    // The tokenizer reports an unmatched bracket or quote only by position.
    let found = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .nth(line.saturating_sub(1))
        .and_then(|line| line.chars().nth(column.saturating_sub(1)));
    let reason = match (error.to_string(), found) {
        (reason, Some(found)) if reason == "cannot parse string into token stream" => match found {
            '(' | '[' | '{' => format!("this `{found}` has no matching closing bracket"),
            ')' | ']' | '}' => format!("this `{found}` does not match an open bracket"),
            '"' | '\'' => format!("this quote starts a literal that is never closed ({reason})"),
            _ => format!("cannot read Rust code from `{found}` on"),
        },
        (reason, _) => reason,
    };
    let excerpt = adze_tool::source_excerpt::line_excerpt(text, line, column.saturating_sub(1), 1)
        .map(|excerpt| format!("\n{excerpt}"))
        .unwrap_or_default();
    anyhow!(
        "Grammar syntax is invalid: {}:{line}:{column}: {reason}{excerpt}",
        path.display()
    )
}

/// Tell a reader who brings a Tree-sitter grammar how to use it. Reading it as
/// Rust would only complain about a quote or a bracket.
pub(super) fn refuse_tree_sitter_grammar(path: &Path) -> Result<()> {
    let is_grammar = path
        .file_name()
        .is_some_and(|name| name == "grammar.js" || name == "grammar.json");
    ensure!(
        !is_grammar,
        "{} is a Tree-sitter grammar. This command reads grammars written in Rust. To build a parser from a Tree-sitter grammar, call `adze_tool::pure_rust_builder::build_parser_from_grammar_js` or `build_parser_from_grammar_json` in `build.rs`. See {IMPORT_GUIDE}",
        path.display()
    );
    Ok(())
}

pub(super) const IMPORT_GUIDE: &str = "https://github.com/EffortlessMetrics/adze/blob/main/docs/how-to/import-a-tree-sitter-grammar.md";

struct Input {
    path: PathBuf,
    span: Span,
}

pub(super) struct Source {
    pub path: PathBuf,
    pub file: syn::File,
    inputs: Vec<Input>,
}

impl Source {
    pub fn read(path: &Path) -> Result<Self> {
        Self::load(path, false)
    }

    pub fn for_docs(path: &Path) -> Result<Self> {
        // An incomplete input list cannot protect every source alias.
        Self::load(path, true)
    }

    fn load(path: &Path, require_all: bool) -> Result<Self> {
        ensure!(
            path.try_exists()?,
            "Grammar file does not exist: {}",
            path.display()
        );
        let mut loader = Loader::new(require_all);
        let file = loader.read(path, directory(path), false)?;
        Ok(Self {
            path: path.to_owned(),
            file,
            inputs: loader.inputs,
        })
    }

    /// Refuse a grammar whose own file or imported files nest too deeply.
    /// Cargo reports any other problem when it builds the grammar.
    pub fn check_nesting(path: &Path) -> Result<()> {
        let mut loader = Loader::new(false);
        match loader.read(path, directory(path), false) {
            Err(error) if loader.too_deep => Err(error),
            _ => Ok(()),
        }
    }

    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.inputs.iter().map(|input| input.path.as_path())
    }

    pub fn build(&self, options: BuildOptions) -> Result<Vec<BuildResult>> {
        build_parser_from_expanded_file(&self.path, &self.file, options).map_err(|error| {
            // Spans from different parse_file calls cannot join. Keep the
            // original declaration location without a second filesystem walk.
            let location =
                error
                    .downcast_ref::<syn::Error>()
                    .or_else(|| match error.downcast_ref() {
                        Some(adze_tool::ToolError::SynError { syn_error }) => Some(syn_error),
                        _ => None,
                    });
            if let Some(syn_error) = location
                && let Some(input) = self
                    .inputs
                    .iter()
                    .find(|input| input.span.join(syn_error.span()).is_some())
            {
                let start = syn_error.span().start();
                // The declaration already names the grammar and owner. Show
                // the underlying reason once, without intermediate build paths.
                let mut message = syn_error.to_string();
                let reason = error.root_cause().to_string();
                if reason != message {
                    message.push_str(": ");
                    message.push_str(&reason);
                }
                // Keep a changed or unreadable file from hiding the error.
                let excerpt = std::fs::read_to_string(&input.path)
                    .ok()
                    .and_then(|text| {
                        adze_tool::source_excerpt::syntax_error_excerpt(&text, syn_error)
                    })
                    .map(|excerpt| format!("\n{excerpt}"))
                    .unwrap_or_default();
                return anyhow!(
                    "{}:{}:{}: {message}{excerpt}",
                    input.path.display(),
                    start.line,
                    start.column + 1
                );
            }
            error
        })
    }
}

fn directory(path: &Path) -> &Path {
    path.parent().unwrap_or_else(|| Path::new(""))
}

// Both #[path] and ordinary modules resolve relative to the import site.
// A hard link in a different directory can have a different finite subtree.
struct ActiveModule {
    file: same_file::Handle,
    parent: PathBuf,
    child_suffix: PathBuf,
    depth: usize,
}

impl ActiveModule {
    fn is_same(&self, other: &Self) -> bool {
        self.file == other.file
            && self.parent == other.parent
            && self.child_suffix == other.child_suffix
    }
}

struct Loader {
    require_all: bool,
    inputs: Vec<Input>,
    active: Vec<ActiveModule>,
    too_deep: bool,
}

impl Loader {
    fn new(require_all: bool) -> Self {
        Self {
            require_all,
            inputs: Vec::new(),
            active: Vec::new(),
            too_deep: false,
        }
    }

    fn read(&mut self, path: &Path, children: &Path, conditional: bool) -> Result<syn::File> {
        ensure!(
            path.is_file(),
            "Grammar path is not a file: {}",
            path.display()
        );
        refuse_tree_sitter_grammar(path)?;
        let parent = directory(path);
        let active = ActiveModule {
            file: same_file::Handle::from_path(path)
                .with_context(|| format!("Could not open grammar file: {}", path.display()))?,
            // The parent exists even when the implicit foo/ for foo.rs
            // does not. Resolve aliases before comparing ancestors.
            parent: parent.join(".").canonicalize()?,
            child_suffix: children.strip_prefix(parent)?.to_owned(),
            depth: 0,
        };
        ensure!(
            !self.active.iter().any(|module| module.is_same(&active)),
            "circular module import: {}",
            path.display()
        );
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Could not read grammar file: {}", path.display()))?;
        // An imported file is read and later walked below its importers.
        let outer = self.active.iter().map(|module| module.depth).sum();
        let depth = nesting::check(&text, outer).map_err(|error| {
            self.too_deep = true;
            syntax_error(path, &text, &error)
        })?;
        let mut file = syn::parse_file(&text).map_err(|error| syntax_error(path, &text, &error))?;
        self.inputs.push(Input {
            path: path.to_owned(),
            span: file.span(),
        });
        self.active.push(ActiveModule { depth, ..active });
        let mut modules = Modules {
            loader: self,
            source: path,
            children: Some(children.to_owned()),
            explicit: directory(path).to_owned(),
            conditional,
            error: None,
        };
        modules.visit_file_mut(&mut file);
        let error = modules.error;
        self.active.pop();
        match error {
            Some(error) => Err(error),
            None => Ok(file),
        }
    }
}

fn has_condition(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| attributes::conditional(&attr.meta))
}

struct Modules<'a> {
    loader: &'a mut Loader,
    source: &'a Path,
    // For an implicit foo.rs, ordinary children live in foo/, while
    // #[path] is relative to the directory containing foo.rs.
    // Blocks have no implicit search directory until an explicit path
    // establishes one. Their inline modules still extend the path base.
    children: Option<PathBuf>,
    explicit: PathBuf,
    conditional: bool,
    error: Option<anyhow::Error>,
}

impl Modules<'_> {
    fn expand(&mut self, item: &mut ItemMod) -> Result<()> {
        let path = attributes::module_path(&item.attrs)?;
        // Rust normalizes identifiers to NFC, but a path string is literal.
        let name: String = item.ident.unraw().to_string().nfc().collect();
        let explicit = path.map(|p| self.explicit.join(p));
        let subdir = self.children.as_ref().unwrap_or(&self.explicit).join(&name);
        let conditional = self.conditional || has_condition(&item.attrs);

        if let Some((_, items)) = &mut item.content {
            let has_directory = explicit.is_some() || self.children.is_some();
            let dir = explicit.unwrap_or(subdir);
            let mut nested = Modules {
                loader: self.loader,
                source: self.source,
                children: has_directory.then(|| dir.clone()),
                explicit: dir,
                conditional,
                error: None,
            };
            for child in items {
                nested.visit_item_mut(child);
            }
            self.error = nested.error;
            return Ok(());
        }

        let (file, children) = if let Some(file) = explicit {
            if !file.try_exists()? {
                return self.unavailable(
                    item,
                    conditional,
                    format!("Could not find module file. Expected {}.", file.display()),
                );
            }
            let children = directory(&file).to_owned();
            (file, children)
        } else {
            if self.children.is_none() {
                return self.unavailable(
                    item,
                    conditional,
                    format!(
                        "A file module in a block requires an explicit #[path = \"{name}.rs\"]."
                    ),
                );
            }
            let flat = subdir.with_extension("rs");
            let index = subdir.join("mod.rs");
            match (flat.try_exists()?, index.try_exists()?) {
                (true, true) => bail!(
                    "Found both {} and {}. Keep only one module file.",
                    flat.display(),
                    index.display()
                ),
                (false, false) => {
                    return self.unavailable(
                        item,
                        conditional,
                        format!(
                            "Could not find module file. Expected {} or {}.",
                            flat.display(),
                            index.display()
                        ),
                    );
                }
                (true, false) => (flat, subdir),
                (false, true) => (index, subdir),
            }
        };
        let content = self.loader.read(&file, &children, conditional)?;
        item.attrs.extend(content.attrs);
        item.content = Some((syn::token::Brace::default(), content.items));
        item.semi = None;
        Ok(())
    }

    fn unavailable(&self, item: &ItemMod, conditional: bool, reason: String) -> Result<()> {
        if !conditional || self.loader.require_all {
            bail!("{reason}");
        }
        let start = item.mod_token.span.start();
        eprintln!(
            "warning: conditional module '{}' at {}:{}:{} was not checked. {reason} Use Cargo to verify the active configuration.",
            item.ident,
            self.source.display(),
            start.line,
            start.column + 1
        );
        Ok(())
    }
}

// syn visits attributes before a node's children. Restore the enclosing
// condition before visiting siblings, including arguments and statements.
macro_rules! scoped_visit {
    ($($visit:ident: $ty:ident),* $(,)?) => {$(
        fn $visit(&mut self, node: &mut syn::$ty) {
            let outer = self.conditional;
            visit_mut::$visit(self, node);
            self.conditional = outer;
        }
    )*};
}

impl VisitMut for Modules<'_> {
    fn visit_item_mut(&mut self, item: &mut Item) {
        if self.error.is_some() {
            return;
        }
        let outer = self.conditional;
        visit_mut::visit_item_mut(self, item);
        self.conditional = outer;
        // A missing conditional file is the only successful expansion
        // without a body. Omit it from this analysis after the warning.
        if self.error.is_none() && matches!(item, Item::Mod(m) if m.content.is_none()) {
            *item = Item::Verbatim(Default::default());
        }
    }

    fn visit_block_mut(&mut self, block: &mut syn::Block) {
        let outer = self.children.take();
        visit_mut::visit_block_mut(self, block);
        self.children = outer;
    }

    fn visit_attributes_mut(&mut self, attrs: &mut Vec<Attribute>) {
        self.conditional |= has_condition(attrs);
    }

    scoped_visit! {
        visit_impl_item_mut: ImplItem,
        visit_trait_item_mut: TraitItem,
        visit_foreign_item_mut: ForeignItem,
        visit_stmt_mut: Stmt,
        visit_expr_mut: Expr,
        visit_arm_mut: Arm,
        visit_field_mut: Field,
        visit_field_value_mut: FieldValue,
        visit_field_pat_mut: FieldPat,
        visit_variant_mut: Variant,
        visit_fn_arg_mut: FnArg,
        visit_bare_fn_arg_mut: BareFnArg,
        visit_variadic_mut: Variadic,
        visit_bare_variadic_mut: BareVariadic,
        visit_generic_param_mut: GenericParam,
        visit_pat_mut: Pat,
    }

    fn visit_item_mod_mut(&mut self, item: &mut ItemMod) {
        if let Err(error) = self.expand(item) {
            let start = item.mod_token.span.start();
            self.error = Some(anyhow!(
                "{error:#}\n  module '{}' declared at {}:{}:{}. Check the module file and its path.",
                item.ident,
                self.source.display(),
                start.line,
                start.column + 1
            ));
        }
    }
}
