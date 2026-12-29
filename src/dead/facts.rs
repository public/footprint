//! A file's definitions and the names each one uses, read in the one walk of its tree
//! ([`crate::passes`]). Python, Rust, TypeScript (and JavaScript) and Go.

use std::collections::HashSet;

use big_code_analysis::tree_sitter::Node;

use super::{Def, Facts, Form, Kind, PyBase, Use};
use crate::lang::Language;
use crate::passes::{At, Visitor};

/// Python decorators that only change how a definition is written or called, and register it
/// nowhere (the last name of a dotted one is read too, so `x.setter` and `abc.abstractmethod`
/// are on it). Any other decorator is a hook, a root.
const PY_PLAIN: &[&str] = &[
    "property",
    "setter",
    "getter",
    "deleter",
    "staticmethod",
    "classmethod",
    "abstractmethod",
    "abstractproperty",
    "abstractclassmethod",
    "abstractstaticmethod",
    "overload",
    "override",
    "final",
    "dataclass",
    "total_ordering",
    "contextmanager",
    "asynccontextmanager",
    "cached_property",
    "cache",
    "lru_cache",
    "wraps",
    "singledispatch",
    "singledispatchmethod",
    "unique",
    "runtime_checkable",
    "no_type_check",
    "type_check_only",
];

/// Rust attributes that only change how an item is written or checked: none registers it.
/// Any other is a hook, a root (`no_mangle`, `export_name`, `used`, a procedural macro's).
const RS_PLAIN: &[&str] = &[
    "derive",
    "inline",
    "must_use",
    "cfg",
    "cfg_attr",
    "allow",
    "warn",
    "deny",
    "forbid",
    "expect",
    "doc",
    "repr",
    "non_exhaustive",
    "deprecated",
    "track_caller",
    "cold",
    "ignore",
    "should_panic",
    "automatically_derived",
    "serde",
    "async_trait",
    "rustfmt::",
    "clippy::",
];

/// The walk's pass for one file.
pub struct DeadPass<'a> {
    language: Language,
    code: &'a [u8],
    defs: Vec<Def>,
    /// The definitions being walked: (node id, index in `defs`).
    frames: Vec<(usize, u32)>,
    /// For each definition, the byte range before its body (its signature or bases).
    sig_ranges: Vec<(usize, usize)>,
    module_uses: Vec<Use>,
    strings: Vec<String>,
    dotted: Vec<(String, String)>,
    build_names: Vec<String>,
    all_names: Option<Vec<String>>,
    main_guard: bool,
    imports: Vec<String>,
    /// Python: where the text of its strings is (and whether the string is raw), and whether the file looks names up at run
    /// time (`getattr(x, name)`, `globals()[name]`): only then are the words names it may reach.
    word_spans: Vec<(u32, u32, bool)>,
    dynamic: bool,
    pub_use_names: Vec<String>,
    pub_globs: Vec<String>,
    mods: Vec<(String, bool)>,
    /// Rust: the impls being walked (node id, type name, trait name).
    impls: Vec<(usize, Option<String>, Option<String>)>,
    /// Rust: the token trees being walked.
    macros: Vec<usize>,
    /// `import x as y` / `use a::x as y`: (alias, original). A use of the alias is a use of the
    /// original; an import alone is not a use.
    aliases: Vec<(String, String)>,
    /// Python imports with module paths (see [`Facts::py_imports`]).
    py_imports: Vec<(String, String, Option<String>, u8)>,
    /// TypeScript exported names (see [`Facts::exported_names`]).
    exported_names: Vec<String>,
    /// TypeScript: the name a default export declares, when it has one.
    ts_default_export: Option<String>,
    /// TypeScript: modules a wildcard `export * from` names, as written.
    ts_export_stars: Vec<String>,
    /// TypeScript: default imports: (local name, module as written).
    ts_default_imports: Vec<(String, String)>,
    /// TypeScript namespace imports (`import * as ns`): `ns.member` is a use of `member`.
    ts_namespaces: HashSet<String>,
    /// Go package name (see [`Facts::go_package`]).
    go_package: Option<String>,
    /// Go imported package names, including aliases: `pkg.Name` is a use of `Name`.
    go_packages: HashSet<String>,
    /// The names the uses hold, one allocation each.
    names: std::collections::HashMap<String, super::Name>,
    /// The kinds this file looks at, by kind id, set on its first node.
    kinds: Option<&'static [bool]>,
    impl_kind_id: Option<u16>,
}

fn is_identifier(t: &str) -> bool {
    t.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && t.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// Identifiers joined by dots, at least one dot is outside: `a.b.c` (the part before the last).
fn is_dotted_path(head: &str) -> bool {
    head.split('.').all(is_identifier)
}

/// A string's text without its escapes (`\n`, `\t`, `\x41`, `\u00e9`): they are not words.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let skip = match chars.next() {
            Some('N') => {
                // `\N{LATIN SMALL LETTER A}`: the name up to the closing brace.
                for c in chars.by_ref() {
                    if c == '}' {
                        break;
                    }
                }
                0
            }
            Some('x') => 2,
            Some('u') => 4,
            Some('U') => 8,
            _ => 0,
        };
        for _ in 0..skip {
            chars.next();
        }
        out.push(' ');
    }
    out
}

/// A string written out, with nothing computed in it (an f-string with a field is not).
fn is_literal(n: Node<'_>) -> bool {
    n.kind() == "string" && {
        let mut cur = n.walk();
        !n.children(&mut cur).any(|k| k.kind() == "interpolation")
    }
}

/// The kinds a pass looks at, by kind id (built once per grammar).
fn interesting(n: Node<'_>, language: Language) -> &'static [bool] {
    use std::sync::{Mutex, OnceLock};
    static PY: OnceLock<Vec<bool>> = OnceLock::new();
    static RS: OnceLock<Vec<bool>> = OnceLock::new();
    static GO: OnceLock<Vec<bool>> = OnceLock::new();
    // `.ts` uses the TypeScript grammar; `.js`, `.jsx` and `.tsx` use the TSX grammar, and their
    // kind ids differ: one table for both would read the wrong kinds.
    static TS: OnceLock<
        Mutex<std::collections::HashMap<big_code_analysis::tree_sitter::Language, &'static [bool]>>,
    > = OnceLock::new();
    let table = |cell: &'static OnceLock<Vec<bool>>, names: &[&str]| -> &'static [bool] {
        cell.get_or_init(|| kinds_for(n, names)).as_slice()
    };
    match language {
        Language::Python => table(
            &PY,
            &[
                "import_statement",
                "import_from_statement",
                "future_import_statement",
                "function_definition",
                "class_definition",
                "assignment",
                "augmented_assignment",
                "if_statement",
                "string",
                "call",
                "subscript",
                "identifier",
            ],
        ),
        Language::Rust => table(
            &RS,
            &[
                "use_declaration",
                "mod_item",
                "attribute_item",
                "inner_attribute_item",
                "impl_item",
                "macro_invocation",
                "token_tree",
                "function_item",
                "struct_item",
                "enum_item",
                "union_item",
                "trait_item",
                "type_item",
                "const_item",
                "static_item",
                "macro_definition",
                "string_literal",
                "raw_string_literal",
                "identifier",
                "type_identifier",
                "field_identifier",
            ],
        ),
        Language::Go => table(
            &GO,
            &[
                "package_clause",
                "import_declaration",
                "import_spec",
                "function_declaration",
                "method_declaration",
                "type_declaration",
                "type_spec",
                "type_alias",
                "const_declaration",
                "const_spec",
                "var_declaration",
                "var_spec",
                "selector_expression",
                "keyed_element",
                "field_declaration",
                "method_elem",
                "parameter_declaration",
                "variadic_parameter_declaration",
                "type_parameter_declaration",
                "short_var_declaration",
                "assignment_statement",
                "range_clause",
                "interpreted_string_literal",
                "raw_string_literal",
                "identifier",
                "type_identifier",
                "field_identifier",
                "package_identifier",
            ],
        ),
        Language::TypeScript | Language::JavaScript => {
            let names = &[
                "import_statement",
                "export_statement",
                "export_clause",
                "export_specifier",
                "import_specifier",
                "namespace_import",
                "function_declaration",
                "generator_function_declaration",
                "class_declaration",
                "abstract_class_declaration",
                "method_definition",
                "lexical_declaration",
                "variable_declaration",
                "variable_declarator",
                "public_field_definition",
                "interface_declaration",
                "type_alias_declaration",
                "enum_declaration",
                "decorator",
                "method_signature",
                "property_signature",
                "pair",
                "required_parameter",
                "optional_parameter",
                "rest_pattern",
                "object_pattern",
                "array_pattern",
                "type_parameter",
                "jsx_opening_element",
                "jsx_self_closing_element",
                "jsx_attribute",
                "jsx_namespace_name",
                "string",
                "template_string",
                "identifier",
                "type_identifier",
                "property_identifier",
                "private_property_identifier",
                "shorthand_property_identifier",
                "member_expression",
                "subscript_expression",
            ];
            let grammar = (*n.language()).clone();
            let map = TS.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
            let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(&t) = guard.get(&grammar) {
                return t;
            }
            let t: &'static [bool] = Box::leak(kinds_for(n, names).into_boxed_slice());
            guard.insert(grammar, t);
            t
        }
    }
}

fn kinds_for(n: Node<'_>, names: &[&str]) -> Vec<bool> {
    let lang = n.language();
    let mut t = vec![false; lang.node_kind_count() + 1];
    for name in names {
        for named in [true, false] {
            let id = lang.id_for_node_kind(name, named) as usize;
            if id != 0 && id < t.len() {
                t[id] = true;
            }
        }
    }
    t
}

impl<'a> DeadPass<'a> {
    fn wanted(&mut self, at: &At<'_>) -> bool {
        let t = match self.kinds {
            Some(t) => t,
            None => {
                let t = interesting(at.node, self.language);
                self.kinds = Some(t);
                t
            }
        };
        if t.get(at.node.kind_id() as usize).copied().unwrap_or(true) {
            return true;
        }
        // An impl's header is looked at whatever its kind.
        self.language == Language::Rust && at.parent.is_some_and(|p| self.impl_kind(p))
    }

    fn impl_kind(&mut self, p: Node<'_>) -> bool {
        p.kind_id() == self.impl_id(p)
    }

    fn impl_id(&mut self, p: Node<'_>) -> u16 {
        *self
            .impl_kind_id
            .get_or_insert_with(|| p.language().id_for_node_kind("impl_item", true))
    }

    pub fn new(language: Language, code: &'a [u8]) -> Self {
        DeadPass {
            impl_kind_id: None,
            language,
            code,
            defs: Vec::new(),
            frames: Vec::new(),
            sig_ranges: Vec::new(),
            module_uses: Vec::new(),
            strings: Vec::new(),
            dotted: Vec::new(),
            build_names: Vec::new(),
            all_names: None,
            main_guard: false,
            imports: Vec::new(),
            word_spans: Vec::new(),
            dynamic: false,
            pub_use_names: Vec::new(),
            pub_globs: Vec::new(),
            mods: Vec::new(),
            impls: Vec::new(),
            macros: Vec::new(),
            aliases: Vec::new(),
            py_imports: Vec::new(),
            exported_names: Vec::new(),
            ts_default_export: None,
            ts_export_stars: Vec::new(),
            ts_default_imports: Vec::new(),
            ts_namespaces: HashSet::new(),
            go_package: None,
            go_packages: HashSet::new(),
            names: std::collections::HashMap::new(),
            kinds: None,
        }
    }

    fn intern(&mut self, name: &str) -> super::Name {
        if let Some(&n) = self.names.get(name) {
            return n;
        }
        let n = super::Name::new(name);
        self.names.insert(name.to_owned(), n);
        n
    }

    pub fn finish(mut self) -> Facts {
        for d in &mut self.defs {
            d.uses.sort();
            d.uses.dedup();
        }
        self.module_uses.sort();
        self.module_uses.dedup();
        if self.dynamic {
            for &(a, b, raw) in &self.word_spans {
                let text = String::from_utf8_lossy(&self.code[a as usize..b as usize]);
                let text = if raw {
                    text.into_owned()
                } else {
                    unescaped(&text)
                };
                for w in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
                    if !w.is_empty() && !w.starts_with(|c: char| c.is_ascii_digit()) {
                        self.strings.push(w.to_owned());
                    }
                }
            }
        }
        self.imports.sort();
        self.imports.dedup();
        self.imports.shrink_to_fit();
        self.strings.sort();
        self.dotted.sort();
        self.dotted.dedup();
        self.strings.dedup();
        self.pub_use_names.sort();
        self.pub_use_names.dedup();
        self.pub_globs.sort();
        self.pub_globs.dedup();
        for d in &mut self.defs {
            d.uses.shrink_to_fit();
        }
        self.defs.shrink_to_fit();
        self.module_uses.shrink_to_fit();
        self.strings.shrink_to_fit();
        // Only a file with a `main` can be a build script.
        if !self.defs.iter().any(|d| d.entry) {
            self.build_names.clear();
        }
        self.build_names.sort();
        self.build_names.dedup();
        self.build_names.shrink_to_fit();
        self.pub_use_names.shrink_to_fit();
        self.py_imports.sort();
        self.py_imports.dedup();
        self.py_imports.shrink_to_fit();
        self.exported_names.sort();
        self.exported_names.dedup();
        self.exported_names.shrink_to_fit();
        if matches!(self.language, Language::TypeScript | Language::JavaScript)
            && !self.exported_names.is_empty()
        {
            let exported: HashSet<&str> = self.exported_names.iter().map(String::as_str).collect();
            for d in &mut self.defs {
                if d.owner.is_none() && exported.contains(d.name.as_str()) {
                    d.public = true;
                }
            }
        }
        self.ts_export_stars.sort();
        self.ts_export_stars.dedup();
        self.ts_export_stars.shrink_to_fit();
        self.ts_default_imports.sort();
        self.ts_default_imports.dedup();
        self.ts_default_imports.shrink_to_fit();
        Facts {
            defs: self.defs,
            module_uses: self.module_uses,
            strings: self.strings,
            dotted: self.dotted,
            build_names: self.build_names,
            all_names: self.all_names,
            main_guard: self.main_guard,
            imports: self.imports,
            pub_use_names: self.pub_use_names,
            pub_globs: self.pub_globs,
            mods: self.mods,
            aliases: self.aliases,
            py_imports: self.py_imports,
            exported_names: self.exported_names,
            ts_default_export: self.ts_default_export,
            ts_export_stars: self.ts_export_stars,
            ts_default_imports: self.ts_default_imports,
            go_package: self.go_package,
            code_lines: 0,
        }
    }

    fn text(&self, n: Node<'_>) -> &'a str {
        n.utf8_text(self.code).unwrap_or("")
    }

    fn name_of(&self, n: Node<'_>) -> Option<&'a str> {
        n.child_by_field_name("name").map(|c| self.text(c))
    }

    fn add_use(&mut self, name: &str, form: Form) {
        let frame = self.frames.last().map(|f| f.1);
        self.add_use_in(frame, name, form);
    }

    fn add_use_in(&mut self, frame: Option<u32>, name: &str, form: Form) {
        if name.is_empty() {
            return;
        }
        let u = Use {
            name: self.intern(name),
            form,
        };
        match frame {
            Some(d) => self.defs[d as usize].uses.push(u),
            None => self.module_uses.push(u),
        }
    }

    /// The class whose body evaluates `n`, when `n` is in the signature of a method written
    /// directly in it (a default value, an annotation, the return type: they run when the class
    /// body does, not when the method does), or of a class nested in it (its bases and keywords).
    /// (Decided from the byte range recorded when the frame was pushed: climbing with `parent()`
    /// searches from the root each time, which made names in deep method bodies slow.)
    fn class_of_signature(&self, n: Node<'_>) -> Option<u32> {
        let &(_, d) = self.frames.last()?;
        let owner = self.defs[d as usize].owner?;
        if self.defs[owner as usize].kind != Kind::Class {
            return None;
        }
        // The part of the definition before its body, recorded when the frame was pushed.
        let (from, to) = self.sig_ranges[d as usize];
        (from <= n.start_byte() && n.start_byte() < to).then_some(owner)
    }

    fn add_def(
        &mut self,
        frame_id: usize,
        node: Node<'_>,
        span: Node<'_>,
        name: &str,
        kind: Kind,
    ) -> usize {
        let owner = self.frames.last().map(|f| f.1);
        let idx = self.defs.len();
        let body_before = match node.child_by_field_name("body") {
            Some(b)
                if matches!(
                    node.kind(),
                    "function_definition"
                        | "class_definition"
                        | "function_declaration"
                        | "generator_function_declaration"
                        | "class_declaration"
                        | "abstract_class_declaration"
                        | "method_definition"
                        | "function_item"
                        | "method_declaration"
                        | "type_spec"
                        | "interface_declaration"
                        | "type_alias_declaration"
                        | "enum_declaration"
                        | "variable_declarator"
                ) =>
            {
                (node.start_byte(), b.start_byte())
            }
            _ => (0, 0),
        };
        let _ = frame_id;
        self.sig_ranges.push(body_before);
        self.defs.push(Def {
            name: name.to_owned(),
            kind,
            owner,
            start: span.start_position().row as u32 + 1,
            end: span.end_position().row as u32 + 1,
            public: false,
            hook: false,
            entry: false,
            test: false,
            allow_dead: false,
            dunder: false,
            with_type: None,
            impl_of: None,
            bases: Vec::new(),
            uses: Vec::new(),
            code_lines: 0,
        });
        idx
    }

    fn push_def(&mut self, node: Node<'_>, span: Node<'_>, name: &str, kind: Kind) -> usize {
        let idx = self.add_def(node.id(), node, span, name, kind);
        self.frames.push((node.id(), idx as u32));
        idx
    }

    /// Notes a string that is one identifier.
    fn whole_name(&mut self, content: &str) {
        let ok = !content.is_empty()
            && content
                .chars()
                .next()
                .is_some_and(|c| c.is_alphabetic() || c == '_')
            && content.chars().all(|c| c.is_alphanumeric() || c == '_');
        if ok {
            self.strings.push(content.to_owned());
            return;
        }
        // A dotted path of identifiers (`logging.config.dictConfig`, a handler class in a
        // logging configuration) names its last part when the part before it names something
        // the project has (the sweep decides; see `Facts::dotted`). A host name, a file name or
        // a sentence has no such part.
        if let Some((head, last)) = content.rsplit_once('.')
            && is_dotted_path(head)
            && is_identifier(last)
            && let Some(prev) = head.rsplit('.').next()
        {
            self.dotted.push((prev.to_owned(), last.to_owned()));
        }
    }

    // ---- Python ----

    fn python(&mut self, at: &At<'_>) -> bool {
        let n = at.node;
        match n.kind() {
            "import_statement" | "import_from_statement" | "future_import_statement" => {
                if n.kind() == "import_statement" {
                    self.py_import_statement(n);
                } else if n.kind() == "import_from_statement" {
                    self.py_import_from(n);
                }
                let mut stack = vec![n];
                while let Some(x) = stack.pop() {
                    if x.kind() == "dotted_name" {
                        let t = self.text(x).rsplit('.').next().unwrap_or("");
                        if !t.is_empty() {
                            self.imports.push(t.to_owned());
                        }
                    }
                    if x.kind() == "aliased_import"
                        && let (Some(orig), Some(alias)) = (
                            x.child_by_field_name("name"),
                            x.child_by_field_name("alias"),
                        )
                    {
                        let o = self.text(orig).rsplit('.').next().unwrap_or("").to_owned();
                        self.aliases.push((self.text(alias).to_owned(), o));
                    }
                    let mut cur = x.walk();
                    stack.extend(x.named_children(&mut cur));
                }
                false
            }
            "function_definition" | "class_definition" => {
                self.py_def(at);
                true
            }
            "assignment" | "augmented_assignment" => self.py_assignment(at),
            "if_statement" => {
                if at.parent.is_some_and(|p| p.kind() == "module")
                    && let Some(c) = n.child_by_field_name("condition")
                {
                    let t = self.text(c);
                    if t.contains("__name__") && t.contains("__main__") {
                        self.main_guard = true;
                    }
                }
                true
            }
            "string" => {
                self.py_string(at);
                true
            }
            "call" => {
                self.py_dynamic_call(n);
                true
            }
            "subscript" => {
                if n.child_by_field_name("value")
                    .is_some_and(|v| self.is_scope_call(v))
                    && n.child_by_field_name("subscript")
                        .is_some_and(|k| !is_literal(k))
                {
                    self.dynamic = true;
                }
                true
            }
            "identifier" => {
                self.py_identifier(at);
                false
            }
            _ => true,
        }
    }

    fn py_def(&mut self, at: &At<'_>) {
        let n = at.node;
        let Some(name) = self.name_of(n) else {
            return;
        };
        let decorated = at.parent.filter(|p| p.kind() == "decorated_definition");
        let span = decorated.unwrap_or(n);
        // A method is in the class body, also inside its `if`, `try`, `with` or loop blocks.
        let in_class = {
            let mut up = span.parent();
            while let Some(p) = up
                && matches!(
                    p.kind(),
                    "block"
                        | "if_statement"
                        | "elif_clause"
                        | "else_clause"
                        | "try_statement"
                        | "except_clause"
                        | "except_group_clause"
                        | "finally_clause"
                        | "with_statement"
                        | "for_statement"
                        | "while_statement"
                        | "match_statement"
                        | "case_clause"
                )
            {
                up = p.parent();
            }
            up.zip(self.frames.last())
                .is_some_and(|(c, f)| c.kind() == "class_definition" && c.id() == f.0)
        };
        let is_class = n.kind() == "class_definition";
        let kind = if is_class {
            Kind::Class
        } else if in_class {
            Kind::Method
        } else {
            Kind::Function
        };
        let mut hook = false;
        if let Some(d) = decorated {
            let mut cur = d.walk();
            for dec in d.children(&mut cur).filter(|c| c.kind() == "decorator") {
                let Some(e) = dec.named_child(0) else {
                    continue;
                };
                // `@a.b(args)` and `@a.b` name `a.b`.
                let e = if e.kind() == "call" {
                    e.child_by_field_name("function").unwrap_or(e)
                } else {
                    e
                };
                let full = self.text(e);
                let last = full.rsplit('.').next().unwrap_or(full);
                let plain = PY_PLAIN.contains(&last) || full.starts_with("functools.");
                hook |= !plain;
            }
        }
        // The decorators' own names are used by what is around the definition.
        let dunder = name.starts_with("__") && name.ends_with("__") && name.len() > 4;
        let bases = if is_class {
            self.py_bases(n)
        } else {
            Vec::new()
        };
        // A module's own `__getattr__` or `__dir__` (PEP 562) is called by Python itself.
        hook |= dunder && kind == Kind::Function && self.frames.is_empty();
        let idx = self.push_def(n, span, name, kind);
        let d = &mut self.defs[idx];
        d.public = !name.starts_with('_');
        d.hook = hook;
        d.dunder = dunder && kind == Kind::Method;
        d.bases = bases;
    }

    fn py_import_statement(&mut self, n: Node<'_>) {
        let mut cur = n.walk();
        for c in n.named_children(&mut cur) {
            match c.kind() {
                "dotted_name" => {
                    let text = self.text(c).trim();
                    if let Some(first) = text.split('.').next()
                        && is_identifier(first)
                    {
                        self.py_imports
                            .push((first.to_owned(), first.to_owned(), None, 0));
                    }
                }
                "aliased_import" => {
                    let (Some(name), Some(alias)) = (
                        c.child_by_field_name("name"),
                        c.child_by_field_name("alias"),
                    ) else {
                        continue;
                    };
                    let module = self.text(name).trim();
                    let local = self.text(alias).trim();
                    if is_identifier(local) && module.split('.').all(is_identifier) {
                        self.py_imports
                            .push((local.to_owned(), module.to_owned(), None, 0));
                    }
                }
                _ => {}
            }
        }
    }

    fn py_import_from(&mut self, n: Node<'_>) {
        let Some(module_node) = n.child_by_field_name("module_name") else {
            return;
        };
        let (module, level) = if module_node.kind() == "relative_import" {
            let mut dots = 0u8;
            let mut suffix = String::new();
            let mut cur = module_node.walk();
            for c in module_node.named_children(&mut cur) {
                match c.kind() {
                    "import_prefix" => {
                        dots = self.text(c).chars().filter(|&ch| ch == '.').count() as u8;
                    }
                    "dotted_name" => suffix = self.text(c).trim().to_owned(),
                    _ => {}
                }
            }
            (suffix, dots)
        } else {
            (self.text(module_node).trim().to_owned(), 0)
        };
        if module.split('.').any(|part| !is_identifier(part)) {
            return;
        }
        let module_id = module_node.id();
        let mut cur = n.walk();
        for c in n.named_children(&mut cur) {
            if c.id() == module_id {
                continue;
            }
            match c.kind() {
                "dotted_name" => {
                    let name = self.text(c).trim();
                    if is_identifier(name) {
                        self.py_imports.push((
                            name.to_owned(),
                            module.clone(),
                            Some(name.to_owned()),
                            level,
                        ));
                    }
                }
                "aliased_import" => {
                    let (Some(name), Some(alias)) = (
                        c.child_by_field_name("name"),
                        c.child_by_field_name("alias"),
                    ) else {
                        continue;
                    };
                    let original = self.text(name).trim();
                    let local = self.text(alias).trim();
                    if is_identifier(original) && is_identifier(local) {
                        self.py_imports.push((
                            local.to_owned(),
                            module.clone(),
                            Some(original.to_owned()),
                            level,
                        ));
                    }
                }
                _ => {}
            }
        }
    }

    /// A base written as a name or a path of names, without the whitespace and comments
    /// around the dots (`foo . Bar`, `foo.\n    Bar`).
    fn py_base_path(&self, n: Node<'_>) -> Option<String> {
        match n.kind() {
            "identifier" => {
                let t = self.text(n);
                is_identifier(t).then(|| t.to_owned())
            }
            "attribute" => {
                let base = self.py_base_path(n.child_by_field_name("object")?)?;
                let field = self.text(n.child_by_field_name("attribute")?);
                if !is_identifier(field) {
                    return None;
                }
                Some(format!("{base}.{field}"))
            }
            // `Generic[T]`, `metaclass=M`: the name in front, if any.
            "subscript" => self.py_base_path(n.child_by_field_name("value")?),
            // A call (`make_base()`) is not read as a base.
            _ => None,
        }
    }

    fn py_bases(&self, class: Node<'_>) -> Vec<PyBase> {
        let mut out = Vec::new();
        if let Some(sup) = class.child_by_field_name("superclasses") {
            let mut cur = sup.walk();
            for b in sup.named_children(&mut cur) {
                let Some(path) = self.py_base_path(b) else {
                    continue;
                };
                let last = path.rsplit('.').next().unwrap_or("").to_owned();
                out.push(PyBase {
                    dotted: path.contains('.'),
                    path,
                    last,
                });
            }
        }
        out
    }

    fn py_assignment(&mut self, at: &At<'_>) -> bool {
        let n = at.node;
        let Some(left) = n.child_by_field_name("left") else {
            return true;
        };
        if left.kind() != "identifier" {
            return true;
        }
        let name = self.text(left);
        if name == "__all__" {
            // Its strings are the names of the API, not uses of strings.
            let mut names = self.all_names.take().unwrap_or_default();
            if let Some(r) = n.child_by_field_name("right") {
                let mut stack = vec![r];
                while let Some(x) = stack.pop() {
                    if x.kind() == "string" {
                        let t = self.text(x);
                        let t = t.trim_matches(|c| c == '"' || c == '\'');
                        if !t.is_empty() {
                            names.push(t.to_owned());
                        }
                    } else {
                        let mut cur = x.walk();
                        stack.extend(x.named_children(&mut cur));
                    }
                }
            }
            self.all_names = Some(names);
            return false;
        }
        // A module-level variable: the statement is directly in the module.
        let top = at.parent.is_some_and(|p| {
            p.kind() == "expression_statement" && p.parent().is_some_and(|m| m.kind() == "module")
        });
        if top && self.frames.is_empty() && n.kind() == "assignment" {
            let dunder = name.starts_with("__") && name.ends_with("__");
            if !dunder {
                let idx = self.push_def(n, n, name, Kind::Constant);
                self.defs[idx].public = !name.starts_with('_');
            }
        }
        true
    }

    /// The module a `pub use` glob re-exports (the last name of its path), when the declaration is
    /// in the crate's public tree: not inside an inline module that isn't `pub`. `a::*`, `a::{*}`,
    /// `a::{*, B}` give `a`; `a::{b::*}` gives `b`.
    fn glob_module(&self, wildcard: Node<'_>, decl: Node<'_>) -> Option<String> {
        let mut up = decl.parent();
        while let Some(p) = up {
            if p.kind() == "mod_item"
                && !p
                    .children(&mut p.walk())
                    .any(|c| c.kind() == "visibility_modifier" && self.text(c) == "pub")
            {
                return None;
            }
            up = p.parent();
        }
        let t = self.text(wildcard);
        let own = t.strip_suffix('*').unwrap_or(t).trim_end_matches(':');
        let path = if own.is_empty() || own == "self" {
            // The path is the one before the braces.
            let mut up = wildcard.parent();
            loop {
                let p = up?;
                if p.kind() == "scoped_use_list" {
                    break p.child_by_field_name("path").map(|x| self.text(x))?;
                }
                up = p.parent();
            }
        } else {
            own
        };
        path.rsplit("::")
            .next()
            .filter(|m| !m.is_empty() && !matches!(*m, "self" | "super" | "crate"))
            .map(str::to_owned)
    }

    /// `globals()`, `vars()` or `locals()`.
    fn is_scope_call(&self, n: Node<'_>) -> bool {
        n.kind() == "call"
            && n.child_by_field_name("function").is_some_and(|f| {
                f.kind() == "identifier" && matches!(self.text(f), "globals" | "vars" | "locals")
            })
    }

    /// A lookup of a name known only at run time: `getattr(x, name)` (also set, has, del) with a
    /// second argument that isn't a string literal, or `globals().get(name)`.
    fn py_dynamic_call(&mut self, n: Node<'_>) {
        let Some(f) = n.child_by_field_name("function") else {
            return;
        };
        let Some(args) = n.child_by_field_name("arguments") else {
            return;
        };
        let mut cur = args.walk();
        let args: Vec<Node<'_>> = args.named_children(&mut cur).collect();
        let by_name = f.kind() == "identifier"
            && matches!(self.text(f), "getattr" | "setattr" | "hasattr" | "delattr")
            && args.get(1).is_some_and(|a| !is_literal(*a));
        let by_scope = f.kind() == "attribute"
            && f.child_by_field_name("object")
                .is_some_and(|o| self.is_scope_call(o))
            && f.child_by_field_name("attribute")
                .is_some_and(|a| self.text(a) == "get")
            && args.first().is_some_and(|a| !is_literal(*a));
        if by_name || by_scope {
            self.dynamic = true;
        }
    }

    fn py_string(&mut self, at: &At<'_>) {
        let n = at.node;
        // A docstring is neither a use nor a string for the low level.
        if let Some(p) = at.parent
            && p.kind() == "expression_statement"
            && let Some(block) = p.parent()
            && matches!(block.kind(), "module" | "block")
            && block.named_child(0).is_some_and(|f| f.id() == p.id())
            && (block.kind() == "module"
                || block.parent().is_some_and(|d| {
                    matches!(d.kind(), "function_definition" | "class_definition")
                }))
        {
            return;
        }
        let mut cur = n.walk();
        let kids: Vec<Node<'_>> = n.children(&mut cur).collect();
        let plain = kids
            .iter()
            .all(|k| matches!(k.kind(), "string_start" | "string_content" | "string_end"));
        if !plain {
            return;
        }
        let start = kids.iter().find(|k| k.kind() == "string_start");
        // (An f-string with a field is not `plain`; one without is a string like any other.)
        let prefix_ok = start.is_some();
        if prefix_ok && let Some(c) = kids.iter().find(|k| k.kind() == "string_content") {
            let t = self.text(*c).to_owned();
            let raw =
                start.is_some_and(|s| self.text(*s).chars().any(|c| c.eq_ignore_ascii_case(&'r')));
            self.word_spans
                .push((c.start_byte() as u32, c.end_byte() as u32, raw));
            self.whole_name(&t);
        }
    }

    fn py_identifier(&mut self, at: &At<'_>) {
        let n = at.node;
        let name = self.text(n);
        let Some(p) = at.parent else {
            self.add_use(name, Form::Bare);
            return;
        };
        let is = |field: &str| p.child_by_field_name(field) == Some(n);
        match p.kind() {
            "attribute" if is("attribute") => self.add_use(name, Form::Member),
            // What a definition or a binding names is not a use.
            "function_definition" | "class_definition" if is("name") => {}
            "parameters"
            | "lambda_parameters"
            | "list_splat_pattern"
            | "dictionary_splat_pattern"
            | "typed_parameter" => {}
            "default_parameter" | "typed_default_parameter" if is("name") => {}
            "keyword_argument" if is("name") => {}
            "assignment" if is("left") => {}
            "for_statement" | "for_in_clause" if is("left") => {}
            "global_statement" | "nonlocal_statement" | "as_pattern_target" => {}
            _ => {
                // A bare name directly in a class body (not in a method's) may be a method of
                // that class: `name = cached_property(_get_stem)`, `alias = _plain`.
                let in_body = self
                    .frames
                    .last()
                    .is_some_and(|&(_, d)| self.defs[d as usize].kind == Kind::Class);
                let signature = self.class_of_signature(n);
                let in_class_body = in_body || signature.is_some();
                // (`@name.setter` names the property it completes, not a use of it.)
                let completes = p.kind() == "attribute"
                    && p.child_by_field_name("object") == Some(n)
                    && p.child_by_field_name("attribute")
                        .is_some_and(|a| matches!(self.text(a), "setter" | "getter" | "deleter"));
                // A name written in a class body (unpacked, deleted) is no use of a method.
                let written = in_class_body
                    && (matches!(
                        p.kind(),
                        "pattern_list" | "tuple_pattern" | "list_pattern" | "delete_statement"
                    ) || {
                        // `del a, b` and `del (a, b)`: names in the tuples under a `del`.
                        let mut up = Some(p);
                        while let Some(x) = up
                            && matches!(
                                x.kind(),
                                "expression_list" | "tuple" | "list" | "parenthesized_expression"
                            )
                        {
                            up = x.parent();
                        }
                        up.is_some_and(|x| x.kind() == "delete_statement") && up != Some(p)
                    });
                if written {
                    return;
                }
                let form = if in_class_body && !completes {
                    Form::Path
                } else {
                    Form::Bare
                };
                match signature {
                    Some(c) => self.add_use_in(Some(c), name, form),
                    None => self.add_use(name, form),
                }
            }
        }
    }

    // ---- Rust ----

    /// The attributes written before an item, as text.
    fn rs_attrs(&self, item: Node<'_>) -> Vec<String> {
        let mut out = Vec::new();
        let mut prev = item.prev_sibling();
        while let Some(p) = prev {
            match p.kind() {
                "attribute_item" => out.push(self.text(p).to_owned()),
                "line_comment" | "block_comment" => {}
                _ => break,
            }
            prev = p.prev_sibling();
        }
        out
    }

    fn rust(&mut self, at: &At<'_>) -> bool {
        let n = at.node;
        // An impl's header (its type and trait) is not a use of them: its methods are reached
        // with the type.
        if let Some(p) = at.parent
            && p.kind() == "impl_item"
            && p.child_by_field_name("body") != Some(n)
        {
            // Bounds, where clauses and the type arguments of the header are uses.
            match n.kind() {
                "type_parameters" | "where_clause" => return true,
                "generic_type" => {
                    if let Some(args) = n.child_by_field_name("type_arguments") {
                        let mut stack = vec![args];
                        while let Some(x) = stack.pop() {
                            if x.kind() == "type_identifier" {
                                let t = self.text(x).to_owned();
                                self.add_use(&t, Form::Bare);
                            }
                            let mut cur = x.walk();
                            stack.extend(x.named_children(&mut cur));
                        }
                    }
                    return false;
                }
                _ => return false,
            }
        }
        match n.kind() {
            "use_declaration" => {
                let mut stack = vec![n];
                while let Some(x) = stack.pop() {
                    if x.kind() == "use_as_clause"
                        && let (Some(path), Some(alias)) = (
                            x.child_by_field_name("path"),
                            x.child_by_field_name("alias"),
                        )
                    {
                        let o = self.text(path).rsplit("::").next().unwrap_or("").to_owned();
                        self.aliases.push((self.text(alias).to_owned(), o));
                    }
                    let mut cur = x.walk();
                    stack.extend(x.named_children(&mut cur));
                }
                let vis = n
                    .children(&mut n.walk())
                    .find(|c| c.kind() == "visibility_modifier");
                // Only a plain `pub` re-exports for the crate's users: `pub(crate)` doesn't.
                let plain_pub = vis.is_some_and(|v| self.text(v) == "pub");
                if plain_pub {
                    let mut stack = vec![n];
                    while let Some(x) = stack.pop() {
                        if x.kind() == "use_wildcard"
                            && let Some(m) = self.glob_module(x, n)
                        {
                            self.pub_globs.push(m);
                        }
                        if x.kind() == "identifier" || x.kind() == "type_identifier" {
                            let t = self.text(x).to_owned();
                            self.pub_use_names.push(t);
                        }
                        let mut cur = x.walk();
                        stack.extend(x.named_children(&mut cur));
                    }
                }
                false
            }
            "mod_item" => {
                if n.child_by_field_name("body").is_none() {
                    if let Some(name) = self.name_of(n) {
                        let public = n
                            .children(&mut n.walk())
                            .any(|c| c.kind() == "visibility_modifier" && self.text(c) == "pub");
                        self.mods.push((name.to_owned(), public));
                    }
                    return false;
                }
                true
            }
            "attribute_item" | "inner_attribute_item" => {
                // A string that names code (`serde(default = "path::f")`) is a use of its last
                // segment; the attribute's own words are not uses.
                let mut stack = vec![n];
                while let Some(x) = stack.pop() {
                    if x.kind() == "string_literal" {
                        let t = self.text(x).trim_matches('"').to_owned();
                        let last = t.rsplit("::").next().unwrap_or("").to_owned();
                        self.add_use(&last, Form::Macro);
                    } else if x.kind() == "identifier" {
                        // `#[error("{}", f(.0))]`: code in an attribute's arguments.
                        let t = self.text(x).to_owned();
                        self.add_use(&t, Form::Macro);
                    }
                    let mut cur = x.walk();
                    stack.extend(x.named_children(&mut cur));
                }
                false
            }
            "impl_item" => {
                let ty = n
                    .child_by_field_name("type")
                    .and_then(|t| self.rs_type_name(t));
                let tr = n
                    .child_by_field_name("trait")
                    .and_then(|t| self.rs_type_name(t));
                self.impls.push((n.id(), ty, tr));
                true
            }
            "macro_invocation" => {
                if let Some(m) = n.child_by_field_name("macro") {
                    let (name, form) = if m.kind() == "scoped_identifier" {
                        (
                            m.child_by_field_name("name").map_or("", |x| self.text(x)),
                            Form::Path,
                        )
                    } else {
                        (self.text(m), Form::Bare)
                    };
                    self.add_use(name, form);
                    // The std docs: `write!` and `writeln!` call the `write_fmt` method.
                    if matches!(name, "write" | "writeln") {
                        self.add_use("write_fmt", Form::Member);
                    }
                }
                true
            }
            "token_tree" => {
                self.macros.push(n.id());
                true
            }
            "function_item" | "struct_item" | "enum_item" | "union_item" | "trait_item"
            | "type_item" | "const_item" | "static_item" | "macro_definition" => {
                self.rs_def(at);
                true
            }
            "string_literal" => {
                self.rs_string(n);
                false
            }
            "raw_string_literal" => {
                // `r"..."`, `r#"..."#`, `br"..."`: only a build script's reader looks at these.
                self.rs_build_text(self.text(n));
                false
            }
            "identifier" | "type_identifier" | "field_identifier" => {
                self.rs_identifier(at);
                false
            }
            _ => true,
        }
    }

    /// The name of the type an `impl` is for or a trait it implements: its last path segment.
    fn rs_type_name(&self, t: Node<'_>) -> Option<String> {
        match t.kind() {
            "type_identifier" | "identifier" => Some(self.text(t).to_owned()),
            "generic_type" => t
                .child_by_field_name("type")
                .and_then(|x| self.rs_type_name(x)),
            "scoped_type_identifier" | "scoped_identifier" => t
                .child_by_field_name("name")
                .map(|x| self.text(x).to_owned()),
            "reference_type" => t
                .child_by_field_name("type")
                .and_then(|x| self.rs_type_name(x)),
            _ => None,
        }
    }

    fn rs_def(&mut self, at: &At<'_>) {
        let n = at.node;
        // `type Item = T;` in an impl or a trait gives a trait's name to a type: not a definition.
        if n.kind() == "type_item" && at.parent.is_some_and(|p| p.kind() == "declaration_list") {
            return;
        }
        let Some(name) = self.name_of(n) else {
            return;
        };
        let attrs = self.rs_attrs(n);
        let public = n
            .children(&mut n.walk())
            .any(|c| c.kind() == "visibility_modifier" && self.text(c) == "pub");
        let (kind, mut with_type) = match n.kind() {
            "function_item" => {
                let holder = at.parent.filter(|p| p.kind() == "declaration_list");
                let owner = holder.and_then(|h| h.parent());
                match owner {
                    Some(o) if o.kind() == "impl_item" => {
                        let info = self.impls.last().filter(|i| i.0 == o.id()).cloned();
                        let (ty, tr) = info.map_or((None, None), |i| (i.1, i.2));
                        if tr.is_some() {
                            (Kind::Method, ty)
                        } else {
                            (Kind::Method, None)
                        }
                    }
                    Some(o) if o.kind() == "trait_item" => (
                        Kind::Method,
                        o.child_by_field_name("name")
                            .map(|x| self.text(x).to_owned()),
                    ),
                    _ => (Kind::Function, None),
                }
            }
            "const_item" | "static_item" => {
                let holder = at.parent.filter(|p| p.kind() == "declaration_list");
                match holder.and_then(|h| h.parent()) {
                    Some(o) if o.kind() == "impl_item" => {
                        let info = self.impls.last().filter(|i| i.0 == o.id()).cloned();
                        match info {
                            Some((_, ty, Some(_))) => {
                                (Kind::Constant, Some(ty.unwrap_or_default()))
                            }
                            _ => (Kind::Constant, None),
                        }
                    }
                    Some(o) if o.kind() == "trait_item" => (
                        Kind::Constant,
                        o.child_by_field_name("name")
                            .map(|x| self.text(x).to_owned()),
                    ),
                    _ => (Kind::Constant, None),
                }
            }
            "macro_definition" => (Kind::Macro, None),
            _ => (Kind::Class, None),
        };
        // A method of a trait implementation for a type fp can't name has no type to wait for.
        let in_trait_impl = matches!(n.kind(), "function_item" | "const_item")
            && self.impls.last().is_some_and(|i| {
                at.parent
                    .and_then(|h| h.parent())
                    .is_some_and(|o| o.id() == i.0)
                    && i.2.is_some()
            });
        let trait_name = self
            .impls
            .last()
            .and_then(|i| if in_trait_impl { i.2.clone() } else { None });
        if in_trait_impl && with_type.is_none() {
            with_type = Some(String::new());
        }
        let impl_of = self
            .impls
            .last()
            .filter(|i| {
                matches!(n.kind(), "function_item" | "const_item")
                    && at
                        .parent
                        .and_then(|h| h.parent())
                        .is_some_and(|o| o.id() == i.0)
            })
            .and_then(|i| i.1.clone());
        let idx = self.push_def(n, n, name, kind);
        self.defs[idx].impl_of = impl_of;
        let mut hook = false;
        let (mut test, mut allow) = (false, false);
        for a in &attrs {
            let inner = a
                .trim_start_matches('#')
                .trim_start_matches('!')
                .trim_start_matches('[')
                .trim_end_matches(']')
                .trim();
            let head = inner.split(['(', '=', ' ']).next().unwrap_or("").trim();
            // `cfg(test)` items are test code by the file's inline test regions (set in measure_file).
            if head == "test" || head.ends_with("::test") {
                test = true;
            }
            if head == "allow" && inner.contains("dead_code") {
                allow = true;
            }
            let plain = RS_PLAIN
                .iter()
                .any(|p| head == *p || (p.ends_with("::") && head.starts_with(p)))
                || head == "test"
                || head.ends_with("::test");
            hook |= !plain;
        }
        // A name that starts with `_` is written to be unused (rustc says nothing of it): a type
        // check or a doctest holder. `const _: () = assert!(..)` is a check made at compile time; a `static` of an `extern`
        // block is defined by the linker's other side.
        let in_extern = at
            .parent
            .and_then(|h| h.parent())
            .is_some_and(|o| o.kind() == "foreign_mod_item");
        hook |= name.starts_with('_') || in_extern;
        let entry = name == "main" && kind == Kind::Function && self.frames.len() == 1;
        let d = &mut self.defs[idx];
        d.public = public;
        d.hook = hook;
        d.test = test;
        d.allow_dead = allow;
        d.entry = entry;
        d.with_type = with_type;
        if let Some(t) = trait_name {
            let name = self.intern(&t);
            self.defs[idx].uses.push(Use {
                name,
                form: Form::Bare,
            });
        }
    }

    fn rs_string(&mut self, n: Node<'_>) {
        let t = self.text(n);
        let inner = t.trim_start_matches('b').trim_matches('"').to_owned();
        if !self.macros.is_empty() {
            // A format string captures names: `{MAX}`, `{x:WIDTH$}`, `{:w$}`.
            let b = inner.as_bytes();
            let mut i = 0;
            while i < b.len() {
                if b[i] == b'{' {
                    if b.get(i + 1) == Some(&b'{') {
                        i += 2;
                        continue;
                    }
                    let end = inner[i + 1..].find('}').map_or(b.len(), |e| i + 1 + e);
                    let spec = &inner[i + 1..end];
                    let (arg, fmt) = spec.split_once(':').unwrap_or((spec, ""));
                    let words = |s: &str| -> Vec<String> {
                        s.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                            .filter(|w| !w.is_empty())
                            .map(str::to_owned)
                            .collect()
                    };
                    for w in words(arg) {
                        if !w.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                            self.add_use(&w, Form::Macro);
                        }
                    }
                    // `width$` and `.prec$` name an argument or a constant.
                    for part in fmt.split('$').collect::<Vec<_>>().windows(2) {
                        let name: String = part[0]
                            .chars()
                            .rev()
                            .take_while(|c| c.is_alphanumeric() || *c == '_')
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect();
                        if !name.is_empty() && !name.chars().all(|c| c.is_ascii_digit()) {
                            self.add_use(&name, Form::Macro);
                        }
                    }
                    i = end + 1;
                } else {
                    i += 1;
                }
            }
        }
        self.whole_name(&inner);
        self.rs_build_text(t);
    }

    /// The names a string literal gives a build script (`t` is its source text, quotes included).
    fn rs_build_text(&mut self, t: &str) {
        let raw = t.starts_with('r') || t.starts_with("br");
        let body = match (t.find('"'), t.rfind('"')) {
            (Some(a), Some(b)) if b > a => &t[a + 1..b],
            _ => "",
        };
        if raw {
            super::build_script::names(body, &mut self.build_names);
        } else {
            let joined = super::build_script::join_lines(body);
            super::build_script::names(&unescaped(&joined), &mut self.build_names);
        }
    }

    fn rs_identifier(&mut self, at: &At<'_>) {
        let n = at.node;
        let name = self.text(n);
        let in_macro = !self.macros.is_empty();
        let Some(p) = at.parent else {
            self.add_use(name, if in_macro { Form::Macro } else { Form::Bare });
            return;
        };
        // Only these parents give a name a meaning of its own: asking for the field of every
        // identifier's parent is work for nothing.
        let pk = p.kind();
        let defines = pk.ends_with("_item")
            || matches!(
                pk,
                "enum_variant" | "field_declaration" | "associated_type" | "macro_definition"
            );
        let scoped = matches!(pk, "scoped_identifier" | "scoped_type_identifier");
        let is_name = (defines || scoped) && p.child_by_field_name("name") == Some(n);
        // The name a definition gives is not a use of it.
        if is_name && defines {
            return;
        }
        let form = if in_macro {
            Form::Macro
        } else if n.kind() == "field_identifier" {
            Form::Member
        } else if is_name && scoped {
            Form::Path
        } else {
            Form::Bare
        };
        self.add_use(name, form);
    }

    // ---- TypeScript (and JavaScript, read with the TypeScript grammar) ----

    fn ts_exported_parent(n: Node<'_>) -> bool {
        n.parent().is_some_and(|p| p.kind() == "export_statement")
    }

    fn ts_var_top(n: Node<'_>) -> Option<Node<'_>> {
        let p = n.parent()?;
        if !matches!(p.kind(), "lexical_declaration" | "variable_declaration") {
            return None;
        }
        let up = p.parent()?;
        (up.kind() == "program" || up.kind() == "export_statement").then_some(up)
    }

    fn ts_has_decorator(n: Node<'_>) -> bool {
        let mut cur = n.walk();
        n.named_children(&mut cur).any(|c| c.kind() == "decorator")
    }

    fn ts_public_name(n: &str) -> bool {
        !n.starts_with('#')
    }

    fn text_unquoted(&self, n: Node<'_>) -> String {
        let t = self.text(n).trim();
        let t = if t.len() >= 2
            && ((t.starts_with('"') && t.ends_with('"'))
                || (t.starts_with('\'') && t.ends_with('\''))
                || (t.starts_with('`') && t.ends_with('`')))
        {
            &t[1..t.len() - 1]
        } else {
            t
        };
        t.to_owned()
    }

    fn is_in_field(&self, p: Node<'_>, n: Node<'_>, field: &str) -> bool {
        let mut cur = p.walk();
        p.children_by_field_name(field, &mut cur)
            .any(|c| c.id() == n.id())
    }

    fn ts_starts_word(t: &str, word: &str) -> bool {
        let t = t.trim_start();
        t.strip_prefix(word)
            .is_some_and(|r| r.is_empty() || r.chars().next().is_some_and(char::is_whitespace))
    }

    fn ts_type_only_import(&self, n: Node<'_>) -> bool {
        let t = self.text(n).trim_start();
        t.strip_prefix("import")
            .is_some_and(|r| Self::ts_starts_word(r, "type"))
    }

    fn ts_is_default_export(&self, n: Node<'_>) -> bool {
        let t = self.text(n).trim_start();
        t.strip_prefix("export")
            .is_some_and(|r| Self::ts_starts_word(r, "default"))
    }

    fn ts_import(&mut self, n: Node<'_>) {
        let type_only = self.ts_type_only_import(n);
        let source = n
            .child_by_field_name("source")
            .map(|s| self.text_unquoted(s))
            .unwrap_or_default();
        let mut stack = vec![n];
        while let Some(x) = stack.pop() {
            match x.kind() {
                "import_specifier" => {
                    let spec_type = type_only || Self::ts_starts_word(self.text(x), "type");
                    let name = x.child_by_field_name("name").map(|c| self.text_unquoted(c));
                    let alias = x
                        .child_by_field_name("alias")
                        .map(|c| self.text_unquoted(c));
                    if let Some(name) = name {
                        let local = alias.clone().unwrap_or_else(|| name.clone());
                        if !local.is_empty() && local != name {
                            self.aliases.push((local, name.clone()));
                        }
                        if !spec_type && !name.is_empty() {
                            self.add_use(&name, Form::Bare);
                        }
                    }
                }
                "import_clause" => {
                    let mut cur = x.walk();
                    for c in x.named_children(&mut cur) {
                        if c.kind() == "identifier" {
                            let local = self.text(c).to_owned();
                            if !source.is_empty() {
                                self.ts_default_imports
                                    .push((local.clone(), source.clone()));
                            }
                            if !type_only {
                                self.add_use(&local, Form::Bare);
                            }
                        }
                    }
                }
                "namespace_import" => {
                    if let Some(id) = x.named_child(0) {
                        self.ts_namespaces.insert(self.text(id).to_owned());
                    }
                }
                _ => {}
            }
            let mut cur = x.walk();
            stack.extend(x.named_children(&mut cur));
        }
    }

    fn ts_export(&mut self, n: Node<'_>) {
        let mut cur = n.walk();
        for c in n.named_children(&mut cur) {
            if c.kind() == "export_clause" {
                let mut cc = c.walk();
                for spec in c.named_children(&mut cc) {
                    if spec.kind() != "export_specifier" {
                        continue;
                    }
                    if let Some(name) = spec.child_by_field_name("name") {
                        let t = self.text_unquoted(name);
                        if !t.is_empty() {
                            self.exported_names.push(t);
                        }
                    }
                    if let Some(alias) = spec.child_by_field_name("alias") {
                        let t = self.text_unquoted(alias);
                        if !t.is_empty() {
                            self.exported_names.push(t);
                        }
                    }
                }
            }
        }
        let lead = self.text(n).trim_start();
        if let Some(r) = lead.strip_prefix("export")
            && let Some(r) = r.trim_start().strip_prefix('*')
            && !r.trim_start().starts_with("as")
            && let Some(src) = n.child_by_field_name("source")
        {
            let source = self.text_unquoted(src);
            if !source.is_empty() {
                self.ts_export_stars.push(source);
            }
        }
        // `export default foo;` names the value it exports.
        if self.ts_is_default_export(n)
            && let Some(v) = n.child_by_field_name("value")
            && matches!(v.kind(), "identifier" | "type_identifier")
        {
            let t = self.text(v).to_owned();
            if !t.is_empty() {
                self.ts_default_export = Some(t.clone());
                self.exported_names.push(t);
            }
        }
    }

    fn ts_add_exported(&mut self, name: &str) {
        if !name.is_empty() {
            self.exported_names.push(name.to_owned());
        }
    }

    fn ts_member_bare(&self, p: Node<'_>, name: &str) -> bool {
        let _ = name;
        if let Some(obj) = p.child_by_field_name("object")
            && obj.kind() == "identifier"
            && self.ts_namespaces.contains(self.text(obj))
        {
            return true;
        }
        p.parent().is_some_and(|up| {
            matches!(
                up.kind(),
                "jsx_opening_element" | "jsx_self_closing_element"
            ) && up.child_by_field_name("name") == Some(p)
        })
    }

    fn ts_name(&mut self, at: &At<'_>) {
        let n = at.node;
        let name = self.text(n);
        let Some(p) = at.parent else {
            self.add_use(name, Form::Bare);
            return;
        };
        let pk = p.kind();
        match n.kind() {
            "property_identifier" | "private_property_identifier" => {
                if matches!(
                    pk,
                    "method_definition"
                        | "public_field_definition"
                        | "method_signature"
                        | "property_signature"
                        | "pair"
                        | "jsx_attribute"
                        | "jsx_namespace_name"
                        | "enum_assignment"
                ) {
                    return;
                }
                if pk == "member_expression" && self.is_in_field(p, n, "property") {
                    let form = if self.ts_member_bare(p, name) {
                        Form::Bare
                    } else {
                        Form::Member
                    };
                    self.add_use(name, form);
                }
            }
            "shorthand_property_identifier" | "shorthand_property_identifier_pattern" => {
                self.add_use(name, Form::Bare);
            }
            "type_identifier" => {
                if matches!(
                    pk,
                    "class_declaration"
                        | "abstract_class_declaration"
                        | "interface_declaration"
                        | "type_alias_declaration"
                        | "type_parameter"
                ) && self.is_in_field(p, n, "name")
                {
                    return;
                }
                self.add_use(name, Form::Bare);
            }
            "identifier" => {
                match pk {
                    "function_declaration"
                    | "generator_function_declaration"
                    | "class_declaration"
                    | "abstract_class_declaration"
                    | "interface_declaration"
                    | "type_alias_declaration"
                    | "enum_declaration"
                        if self.is_in_field(p, n, "name") =>
                    {
                        return;
                    }
                    "variable_declarator" if self.is_in_field(p, n, "name") => return,
                    "required_parameter" | "optional_parameter"
                        if self.is_in_field(p, n, "name") || self.is_in_field(p, n, "pattern") =>
                    {
                        return;
                    }
                    "rest_pattern"
                    | "object_pattern"
                    | "array_pattern"
                    | "pair_pattern"
                    | "object_assignment_pattern" => return,
                    "import_statement" | "import_clause" | "import_specifier"
                    | "namespace_import" | "named_imports" | "export_specifier"
                    | "export_clause" => return,
                    "export_statement" if self.is_in_field(p, n, "value") => return,
                    "pair" if self.is_in_field(p, n, "key") => return,
                    "labeled_statement" | "break_statement" | "continue_statement" => return,
                    "jsx_attribute" | "jsx_namespace_name" => return,
                    "method_definition"
                    | "public_field_definition"
                    | "method_signature"
                    | "property_signature"
                        if self.is_in_field(p, n, "name") =>
                    {
                        return;
                    }
                    "member_expression" if self.is_in_field(p, n, "property") => {
                        let form = if self.ts_member_bare(p, name) {
                            Form::Bare
                        } else {
                            Form::Member
                        };
                        self.add_use(name, form);
                        return;
                    }
                    _ => {}
                }
                self.add_use(name, Form::Bare);
            }
            _ => {}
        }
    }

    fn typescript(&mut self, at: &At<'_>) -> bool {
        let n = at.node;
        match n.kind() {
            "import_statement" => {
                self.ts_import(n);
                return false;
            }
            "export_statement" => {
                self.ts_export(n);
                return true;
            }
            "function_declaration" | "generator_function_declaration" => {
                let Some(name) = self.name_of(n).map(str::to_owned) else {
                    return true;
                };
                let idx = self.push_def(n, n, &name, Kind::Function);
                let exported = Self::ts_exported_parent(n);
                self.defs[idx].public = exported;
                if exported {
                    self.ts_add_exported(&name);
                    if n.parent().is_some_and(|p| self.ts_is_default_export(p)) {
                        self.ts_default_export = Some(name.clone());
                    }
                }
                return true;
            }
            "class_declaration" | "abstract_class_declaration" => {
                let Some(name) = self.name_of(n).map(str::to_owned) else {
                    return true;
                };
                let idx = self.push_def(n, n, &name, Kind::Class);
                let exported = Self::ts_exported_parent(n);
                self.defs[idx].public = exported;
                if exported {
                    self.ts_add_exported(&name);
                    if n.parent().is_some_and(|p| self.ts_is_default_export(p)) {
                        self.ts_default_export = Some(name.clone());
                    }
                }
                if Self::ts_has_decorator(n) {
                    self.defs[idx].hook = true;
                }
                return true;
            }
            "interface_declaration" | "type_alias_declaration" | "enum_declaration" => {
                let Some(name) = self.name_of(n).map(str::to_owned) else {
                    return true;
                };
                let idx = self.push_def(n, n, &name, Kind::Class);
                let exported = Self::ts_exported_parent(n);
                self.defs[idx].public = exported;
                if exported {
                    self.ts_add_exported(&name);
                }
                return true;
            }
            "method_definition" => {
                let Some(name) = self.name_of(n).map(str::to_owned) else {
                    return true;
                };
                if name == "constructor" {
                    let idx = self.push_def(n, n, &name, Kind::Method);
                    self.defs[idx].public = false;
                    self.defs[idx].hook = true;
                    return true;
                }
                let idx = self.push_def(n, n, &name, Kind::Method);
                let mut cur = n.walk();
                let private = name.starts_with('#')
                    || n.named_children(&mut cur)
                        .any(|c| c.kind() == "accessibility_modifier" && self.text(c) == "private");
                let mut cur = n.walk();
                let override_ = n
                    .named_children(&mut cur)
                    .any(|c| c.kind() == "override_modifier");
                self.defs[idx].public = !private && Self::ts_public_name(&name);
                self.defs[idx].hook = override_ || Self::ts_has_decorator(n);
                return true;
            }
            "variable_declarator" => {
                let up = Self::ts_var_top(n);
                let Some(up) = up else {
                    return true;
                };
                let Some(name_node) = n.child_by_field_name("name") else {
                    return true;
                };
                if name_node.kind() != "identifier" {
                    return true;
                }
                let name = self.text(name_node).to_owned();
                let kind = match n.child_by_field_name("value").map(|v| v.kind()) {
                    Some("arrow_function" | "function_expression" | "function") => Kind::Function,
                    Some("class") => Kind::Class,
                    _ => Kind::Constant,
                };
                let idx = self.push_def(n, n, &name, kind);
                let exported = up.kind() == "export_statement";
                self.defs[idx].public = exported;
                if exported {
                    self.ts_add_exported(&name);
                }
                return true;
            }
            "string" => {
                let pk = at.parent.map(|p| p.kind());
                if matches!(
                    pk,
                    Some(
                        "import_statement"
                            | "export_statement"
                            | "import_specifier"
                            | "export_specifier"
                    )
                ) {
                    return true;
                }
                let inner = self.text_unquoted(n);
                self.whole_name(&inner);
                return true;
            }
            "template_string" => {
                if n.named_child_count() == 0 {
                    let inner = self.text_unquoted(n);
                    self.whole_name(&inner);
                }
                return true;
            }
            _ => {}
        }
        if matches!(
            n.kind(),
            "identifier"
                | "type_identifier"
                | "property_identifier"
                | "private_property_identifier"
                | "shorthand_property_identifier"
        ) {
            self.ts_name(at);
        }
        true
    }

    // ---- Go ----

    fn go_public(name: &str) -> bool {
        name.chars().next().is_some_and(|c| c.is_uppercase())
    }

    fn go_receiver_type(&self, n: Node<'_>) -> Option<String> {
        let mut stack = vec![n];
        while let Some(x) = stack.pop() {
            if x.kind() == "type_identifier" {
                return Some(self.text(x).trim().to_owned());
            }
            let mut cur = x.walk();
            let children: Vec<_> = x.named_children(&mut cur).collect();
            for c in children.into_iter().rev() {
                stack.push(c);
            }
        }
        None
    }

    fn go_import(&mut self, n: Node<'_>) {
        let mut stack = vec![n];
        while let Some(x) = stack.pop() {
            if x.kind() == "import_spec" {
                let alias = x
                    .child_by_field_name("name")
                    .map(|c| self.text(c).to_owned());
                let path = x
                    .child_by_field_name("path")
                    .map(|c| self.text_unquoted(c))
                    .unwrap_or_default();
                let local = match alias.as_deref() {
                    Some("_") | Some(".") => None,
                    Some(a) => Some(a.to_owned()),
                    None => path.rsplit('/').next().map(str::to_owned),
                };
                if let Some(local) = local
                    && !local.is_empty()
                {
                    self.go_packages.insert(local);
                }
                continue;
            }
            let mut cur = x.walk();
            stack.extend(x.named_children(&mut cur));
        }
    }

    fn go_top(n: Node<'_>) -> bool {
        n.parent().is_some_and(|p| p.kind() == "source_file")
    }

    fn go_exported(&mut self, idx: usize, name: &str) {
        self.defs[idx].public = Self::go_public(name);
    }

    fn go_name(&mut self, at: &At<'_>) {
        let n = at.node;
        let name = self.text(n);
        let Some(p) = at.parent else {
            self.add_use(name, Form::Bare);
            return;
        };
        let pk = p.kind();
        match n.kind() {
            "package_identifier" => {}
            "type_identifier" => {
                if matches!(
                    pk,
                    "type_spec" | "type_alias" | "type_parameter_declaration"
                ) && self.is_in_field(p, n, "name")
                {
                    return;
                }
                self.add_use(name, Form::Bare);
            }
            "field_identifier" => {
                if pk == "selector_expression" && self.is_in_field(p, n, "field") {
                    let bare = p.child_by_field_name("operand").is_some_and(|o| {
                        o.kind() == "identifier" && self.go_packages.contains(self.text(o))
                    });
                    self.add_use(name, if bare { Form::Bare } else { Form::Member });
                }
            }
            "identifier" => {
                match pk {
                    "function_declaration" if self.is_in_field(p, n, "name") => return,
                    "parameter_declaration" | "variadic_parameter_declaration"
                        if self.is_in_field(p, n, "name") =>
                    {
                        return;
                    }
                    "const_spec" | "var_spec" if self.is_in_field(p, n, "name") => return,
                    "short_var_declaration" | "assignment_statement" | "range_clause"
                        if self.is_in_field(p, n, "left") =>
                    {
                        return;
                    }
                    "type_parameter_declaration" if self.is_in_field(p, n, "name") => return,
                    "selector_expression" if self.is_in_field(p, n, "operand") => {
                        if self.go_packages.contains(name) {
                            return;
                        }
                    }
                    "keyed_element" if self.is_in_field(p, n, "key") => return,
                    _ => {}
                }
                self.add_use(name, Form::Bare);
            }
            _ => {}
        }
    }

    fn go(&mut self, at: &At<'_>) -> bool {
        let n = at.node;
        match n.kind() {
            "package_clause" => {
                let mut cur = n.walk();
                if let Some(id) = n.named_children(&mut cur).next() {
                    self.go_package = Some(self.text(id).to_owned());
                }
                return false;
            }
            "import_declaration" => {
                self.go_import(n);
                return false;
            }
            "function_declaration" => {
                let Some(name) = self.name_of(n).map(str::to_owned) else {
                    return true;
                };
                let idx = self.push_def(n, n, &name, Kind::Function);
                self.go_exported(idx, &name);
                self.defs[idx].entry = name == "init"
                    || (name == "main" && self.go_package.as_deref() == Some("main"));
                return true;
            }
            "method_declaration" => {
                let Some(name) = self.name_of(n).map(str::to_owned) else {
                    return true;
                };
                let idx = self.push_def(n, n, &name, Kind::Method);
                self.go_exported(idx, &name);
                if let Some(recv) = n.child_by_field_name("receiver")
                    && let Some(t) = self.go_receiver_type(recv)
                    && !t.is_empty()
                {
                    self.defs[idx].impl_of = Some(t);
                }
                return true;
            }
            "type_spec" | "type_alias" => {
                let Some(name_node) = n.child_by_field_name("name") else {
                    return true;
                };
                let name = self.text(name_node).to_owned();
                let idx = self.push_def(n, n, &name, Kind::Class);
                self.go_exported(idx, &name);
                return true;
            }
            "const_spec" | "var_spec" => {
                let Some(decl) = n.parent() else {
                    return true;
                };
                if !Self::go_top(decl) {
                    return true;
                }
                let names: Vec<String> = {
                    let mut cur = n.walk();
                    n.children_by_field_name("name", &mut cur)
                        .filter_map(|c| {
                            let name = self.text(c);
                            (name != "_").then(|| name.to_owned())
                        })
                        .collect()
                };
                if names.is_empty() {
                    return true;
                }
                let mut first = None;
                for name in &names {
                    let idx = self.add_def(n.id(), n, n, name, Kind::Constant);
                    if first.is_none() {
                        first = Some(idx as u32);
                    }
                    self.go_exported(idx, name);
                }
                self.frames.push((n.id(), first.unwrap()));
                return true;
            }
            "interpreted_string_literal" | "raw_string_literal" => {
                if at.parent.is_some_and(|p| p.kind() == "import_spec") {
                    return true;
                }
                let inner = self.text_unquoted(n);
                self.whole_name(&inner);
                return true;
            }
            _ => {}
        }
        if matches!(
            n.kind(),
            "identifier" | "type_identifier" | "field_identifier" | "package_identifier"
        ) {
            self.go_name(at);
        }
        true
    }
}

impl<'t> Visitor<'t> for DeadPass<'_> {
    fn enter(&mut self, at: &At<'t>) -> bool {
        // Most nodes are of no interest: decide by kind id, without the kind's name.
        if !self.wanted(at) {
            return true;
        }
        match self.language {
            Language::Python => self.python(at),
            Language::Rust => self.rust(at),
            Language::TypeScript | Language::JavaScript => self.typescript(at),
            Language::Go => self.go(at),
        }
    }

    fn wants_exit(&self) -> bool {
        true
    }

    fn exit(&mut self, node: Node<'t>) {
        let id = node.id();
        if self.frames.last().is_some_and(|f| f.0 == id) {
            self.frames.pop();
        }
        if self.impls.last().is_some_and(|f| f.0 == id) {
            self.impls.pop();
        }
        if self.macros.last() == Some(&id) {
            self.macros.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typescript_and_tsx_node_kind_tables_are_separate() {
        use big_code_analysis::prelude::{Ast, Source};
        fn find<'t>(n: Node<'t>, kind: &str) -> Option<Node<'t>> {
            if n.kind() == kind {
                return Some(n);
            }
            let mut cur = n.walk();
            for c in n.named_children(&mut cur) {
                if let Some(found) = find(c, kind) {
                    return Some(found);
                }
            }
            None
        }
        let ts = Ast::parse(Source::new(
            big_code_analysis::LANG::Typescript,
            b"function f() { return 1; }\n",
        ))
        .unwrap();
        let tsx = Ast::parse(Source::new(
            big_code_analysis::LANG::Tsx,
            b"function g() { return <div />; }\n",
        ))
        .unwrap();
        let ts_fn = find(ts.as_tree_sitter().root_node(), "function_declaration").unwrap();
        let tsx_fn = find(tsx.as_tree_sitter().root_node(), "function_declaration").unwrap();
        // TypeScript first (as a `.ts` file can be walked first), then TSX.
        assert!(interesting(ts_fn, Language::TypeScript)[ts_fn.kind_id() as usize]);
        assert!(interesting(tsx_fn, Language::TypeScript)[tsx_fn.kind_id() as usize]);
    }
}
