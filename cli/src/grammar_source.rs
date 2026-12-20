//! Load the CLI's Rust input once. Analysis, generation and Markdown must
//! agree on the modules and the files that no output may replace.
use adze_tool::pure_rust_builder::{BuildOptions, BuildResult, build_parser_from_expanded_file};
use anyhow::{Context, Result, anyhow, bail, ensure};
use proc_macro2::Span;
use std::path::{Path, PathBuf};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::visit_mut::{self, VisitMut};
use syn::{Attribute, Item, ItemMod, Meta};

pub(super) fn syntax_error(path: &Path, text: &str, error: &syn::Error) -> anyhow::Error {
    let start = error.span().start();
    // An unexpected EOF can have a call-site span (1:1) instead of a token.
    let (line, column) = if error.span().source_text().is_none()
        && error.to_string().contains("unexpected end of input")
    {
        let end = text.trim_end();
        (
            end.bytes().filter(|b| *b == b'\n').count() + 1,
            end.rsplit('\n').next().unwrap_or_default().chars().count() + 1,
        )
    } else {
        (start.line, start.column + 1)
    };
    anyhow!(
        "Grammar syntax is invalid: {}:{line}:{column}: {error}",
        path.display()
    )
}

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
        let mut loader = Loader {
            require_all,
            inputs: Vec::new(),
            active: Vec::new(),
        };
        let file = loader.read(path, directory(path), false)?;
        Ok(Self {
            path: path.to_owned(),
            file,
            inputs: loader.inputs,
        })
    }

    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.inputs.iter().map(|input| input.path.as_path())
    }

    pub fn build(&self, options: BuildOptions) -> Result<Vec<BuildResult>> {
        build_parser_from_expanded_file(&self.path, &self.file, options).map_err(|error| {
            // Spans from different parse_file calls cannot join. Keep the
            // original declaration location without a second filesystem walk.
            if let Some(adze_tool::ToolError::SynError { syn_error }) = error.downcast_ref()
                && let Some(input) = self
                    .inputs
                    .iter()
                    .find(|input| input.span.join(syn_error.span()).is_some())
            {
                let start = syn_error.span().start();
                return anyhow!(
                    "{}:{}:{}: {error}",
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

struct Loader {
    require_all: bool,
    inputs: Vec<Input>,
    active: Vec<same_file::Handle>,
}

impl Loader {
    fn read(&mut self, path: &Path, children: &Path, conditional: bool) -> Result<syn::File> {
        ensure!(
            path.is_file(),
            "Grammar path is not a file: {}",
            path.display()
        );
        let handle = same_file::Handle::from_path(path)
            .with_context(|| format!("Could not open grammar file: {}", path.display()))?;
        // Siblings can share a file. Only a repeated ancestor is circular.
        ensure!(
            !self.active.contains(&handle),
            "circular module import: {}",
            path.display()
        );
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Could not read grammar file: {}", path.display()))?;
        let mut file = syn::parse_file(&text).map_err(|error| syntax_error(path, &text, &error))?;
        self.inputs.push(Input {
            path: path.to_owned(),
            span: file.span(),
        });
        self.active.push(handle);
        let mut modules = Modules {
            loader: self,
            source: path,
            children: children.to_owned(),
            explicit: directory(path).to_owned(),
            conditional: conditional || has_condition(&file.attrs),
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

// The two empty predicates are independent of Cargo features and targets.
fn constant(condition: &Meta) -> Option<bool> {
    if let Meta::List(list) = condition
        && list.tokens.is_empty()
    {
        if list.path.is_ident("all") {
            return Some(true);
        }
        if list.path.is_ident("any") {
            return Some(false);
        }
    }
    None
}

fn has_condition(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr.parse_args::<Meta>().ok().as_ref().and_then(constant) != Some(true)
    })
}

fn select_path(meta: &Meta, known: bool, selected: &mut Option<PathBuf>) -> Result<()> {
    if meta.path().is_ident("path") {
        ensure!(
            known,
            "cannot resolve a cfg_attr module path without the active Cargo configuration. Select the grammar file directly."
        );
        ensure!(
            selected.is_none(),
            "multiple path attributes on this module"
        );
        if let Meta::NameValue(value) = meta
            && let syn::Expr::Lit(value) = &value.value
            && let syn::Lit::Str(path) = &value.lit
        {
            *selected = Some(path.value().into());
        } else {
            bail!("expected #[path = \"file.rs\"]");
        }
    } else if let Meta::List(list) = meta
        && list.path.is_ident("cfg_attr")
    {
        let args = list.parse_args_with(
            syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated,
        )?;
        let active = args.first().and_then(constant);
        if active != Some(false) {
            for attr in args.iter().skip(1) {
                select_path(attr, known && active == Some(true), selected)?;
            }
        }
    }
    Ok(())
}

struct Modules<'a> {
    loader: &'a mut Loader,
    source: &'a Path,
    // For an implicit foo.rs, ordinary children live in foo/, while
    // #[path] is relative to the directory containing foo.rs.
    children: PathBuf,
    explicit: PathBuf,
    conditional: bool,
    error: Option<anyhow::Error>,
}

impl Modules<'_> {
    fn expand(&mut self, item: &mut ItemMod) -> Result<()> {
        let mut path = None;
        for attr in &item.attrs {
            select_path(&attr.meta, true, &mut path)?;
        }
        let name = item.ident.unraw().to_string();
        let explicit = path.map(|p| self.explicit.join(p));
        let subdir = self.children.join(name);
        let conditional = self.conditional || has_condition(&item.attrs);

        if let Some((_, items)) = &mut item.content {
            let dir = explicit.unwrap_or(subdir);
            let mut nested = Modules {
                loader: self.loader,
                source: self.source,
                children: dir.clone(),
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
                return self.missing(item, conditional, format!("Expected {}.", file.display()));
            }
            let children = directory(&file).to_owned();
            (file, children)
        } else {
            let flat = subdir.with_extension("rs");
            let index = subdir.join("mod.rs");
            match (flat.try_exists()?, index.try_exists()?) {
                (true, true) => bail!(
                    "Found both {} and {}. Keep only one module file.",
                    flat.display(),
                    index.display()
                ),
                (false, false) => {
                    return self.missing(
                        item,
                        conditional,
                        format!("Expected {} or {}.", flat.display(), index.display()),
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

    fn missing(&self, item: &ItemMod, conditional: bool, paths: String) -> Result<()> {
        if !conditional || self.loader.require_all {
            bail!("Could not find module file. {paths}");
        }
        let start = item.mod_token.span.start();
        eprintln!(
            "warning: conditional module '{}' at {}:{}:{} was not checked. {paths} Use Cargo to verify the active configuration.",
            item.ident,
            self.source.display(),
            start.line,
            start.column + 1
        );
        Ok(())
    }
}

impl VisitMut for Modules<'_> {
    fn visit_item_mut(&mut self, item: &mut Item) {
        if self.error.is_some() {
            return;
        }
        let outer = self.conditional;
        self.conditional |= match item {
            Item::Fn(i) => has_condition(&i.attrs),
            Item::Impl(i) => has_condition(&i.attrs),
            Item::Trait(i) => has_condition(&i.attrs),
            Item::Const(i) => has_condition(&i.attrs),
            Item::Static(i) => has_condition(&i.attrs),
            _ => false,
        };
        visit_mut::visit_item_mut(self, item);
        self.conditional = outer;
        // A missing conditional file is the only successful expansion
        // without a body. Omit it from this analysis after the warning.
        if self.error.is_none() && matches!(item, Item::Mod(m) if m.content.is_none()) {
            *item = Item::Verbatim(Default::default());
        }
    }

    fn visit_impl_item_fn_mut(&mut self, method: &mut syn::ImplItemFn) {
        let outer = self.conditional;
        self.conditional |= has_condition(&method.attrs);
        visit_mut::visit_impl_item_fn_mut(self, method);
        self.conditional = outer;
    }

    fn visit_trait_item_fn_mut(&mut self, method: &mut syn::TraitItemFn) {
        let outer = self.conditional;
        self.conditional |= has_condition(&method.attrs);
        visit_mut::visit_trait_item_fn_mut(self, method);
        self.conditional = outer;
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
