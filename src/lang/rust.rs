//! Rust extraction.

use super::*;

// Tree-sitter treats the wildcard as punctuation, but it occupies a tuple slot.
fn tuple_parts(pattern: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = pattern.walk();
    pattern
        .children(&mut cursor)
        .filter(|n| (n.is_named() && !n.is_extra()) || n.kind() == "_")
        .collect()
}

pub fn walk(cx: &mut Cx, root: Node) {
    let mut w = Walker {
        cx,
        own: None,
        impl_trait: UNKNOWN,
        type_params: Vec::new(),
        hoisted: FxHashMap::default(),
        in_tests: false,
    };
    w.items(root);
}

struct Walker<'c, 's> {
    cx: &'c mut Cx<'s>,
    /// The type of the surrounding `impl` or trait: `Self`, and a value of it.
    own: Option<(TyId, TyId)>,
    /// Trait being implemented when inside `impl Trait for Type`.
    impl_trait: TyId,
    type_params: Vec<(Sym, TyId)>,
    /// Block items pre-declared before walking the block's statements.
    hoisted: FxHashMap<usize, u32>,
    /// Inside `#[cfg(test)]`.
    in_tests: bool,
}

/// Smart pointers and guards: using one is using what it holds.
pub(crate) const TRANSPARENT: &[&str] = &[
    "Box",
    "Arc",
    "Rc",
    "Pin",
    "Cow",
    "MutexGuard",
    "RwLockReadGuard",
    "RwLockWriteGuard",
    "Ref",
    "RefMut",
    "ManuallyDrop",
    "LazyLock",
    "LazyCell",
    "AsRef",
    "AsMut",
    "Borrow",
    "BorrowMut",
];
const CONTAINERS: &[&str] = &[
    "Option",
    "Vec",
    "VecDeque",
    "HashSet",
    "BTreeSet",
    "BinaryHeap",
    "RefCell",
    "Cell",
    "Mutex",
    "RwLock",
    "OnceCell",
    "OnceLock",
    "Weak",
    "Peekable",
    "Into",
    "TryInto",
];
const MAPS: &[&str] = &["HashMap", "BTreeMap", "IndexMap", "FxHashMap", "DashMap"];

/// Whether parsing failed, not counting a missing semicolon at the end.
fn is_broken(node: Node) -> bool {
    if !node.has_error() {
        return false;
    }
    if node.is_error() || (node.is_missing() && node.kind() != ";") {
        return true;
    }
    let mut cursor = node.walk();
    node.children(&mut cursor).any(is_broken)
}

impl<'t> Walker<'_, '_> {
    /// Walks items in order, tying each to the attributes above it.
    fn items(&mut self, node: Node<'t>) {
        let mut attributes: Vec<Node> = Vec::new();
        for child in children(node) {
            match child.kind() {
                "attribute_item" => {
                    self.visit_attribute(child);
                    endpoints::rust_attribute(self.cx, child);
                    attributes.push(child);
                }
                "inner_attribute_item" => {}
                _ => {
                    let first = self.cx.defs.len();
                    let is_test = attributes.iter().any(|a| {
                        let text = self.cx.text(*a);
                        text.contains("test]") || text.contains("(test)") || text.contains("test(")
                    });
                    let outer = self.in_tests;
                    self.in_tests |= is_test;
                    self.visit(child);
                    self.in_tests = outer;
                    if let Some(def) = self.cx.defs.get_mut(first)
                        && let Some(a) = attributes.first()
                    {
                        def.start_line = line_of(*a);
                    }
                    if child.kind() == "mod_item"
                        && let Some(path) = attributes.iter().find_map(|a| {
                            let attr = child_of(*a, "attribute")?;
                            if self.cx.text(attr.named_child(0)?) != "path" {
                                return None;
                            }
                            literal(self.cx.text(field(attr, "value")?))
                        })
                        && first < self.cx.defs.len()
                    {
                        let sym = self.cx.sym(path);
                        self.cx.defs[first].ty = self.cx.ty(Ty::ModulePath(sym));
                    }
                    if is_test {
                        for def in &mut self.cx.defs[first..] {
                            def.flags |= flag::TEST;
                        }
                    }
                    attributes.clear();
                }
            }
        }
    }

    /// `#[derive(Foo)]` and attribute macros name things too.
    fn visit_attribute(&mut self, node: Node<'t>) {
        let mut stack = children(node);
        while let Some(part) = stack.pop() {
            if part.kind() == "token_tree" {
                self.token_tree(part);
            } else {
                stack.extend(children(part));
            }
        }
    }

    fn define(&mut self, kind: Kind, name: Node<'t>, node: Node<'t>, end: usize) -> u32 {
        let hoisted = self.hoisted.remove(&node.id());
        let def = match hoisted {
            Some(def) => def,
            None => self.cx.define(kind, name, node),
        };
        self.cx.sign(def, node, end);
        if child_of(node, "visibility_modifier").is_some() {
            self.cx.flag(def, flag::EXPORTED);
        }
        if hoisted.is_none() && !self.cx.at_top() && self.cx.in_function() {
            let sym = self.cx.node_sym(name);
            let ty = self.cx.ty(Ty::Def(def));
            self.cx.declare(sym, ty);
        }
        def
    }

    fn visit(&mut self, node: Node<'t>) -> TyId {
        self.visit_as(node, RefKind::Value, NO_ARGS)
    }

    fn visit_all(&mut self, node: Node<'t>) {
        for child in children(node) {
            self.visit(child);
        }
    }

    fn visit_field(&mut self, node: Node<'t>, name: &str) -> TyId {
        field(node, name).map_or(UNKNOWN, |n| self.visit(n))
    }

    fn visit_as(&mut self, node: Node<'t>, kind: RefKind, args: u8) -> TyId {
        if self.cx.depth >= MAX_DEPTH {
            return UNKNOWN;
        }
        self.cx.depth += 1;
        let ty = self.visit_inner(node, kind, args);
        self.cx.depth -= 1;
        ty
    }

    fn visit_inner(&mut self, node: Node<'t>, kind: RefKind, args: u8) -> TyId {
        match node.kind() {
            // Items.
            "mod_item" => {
                self.module(node);
                UNKNOWN
            }
            "use_declaration" => {
                if self.hoisted.remove(&node.id()).is_some() {
                    return UNKNOWN;
                }
                if let Some(argument) = field(node, "argument") {
                    let first = self.cx.imports.len();
                    self.import(argument, None);
                    let visibility =
                        child_of(node, "visibility_modifier").map_or("", |n| self.cx.text(n));
                    let scope = self.cx.sym(visibility);
                    for import in &mut self.cx.imports[first..] {
                        import.module = scope;
                        import.reexport = visibility == "pub";
                    }
                }
                UNKNOWN
            }
            "struct_item" | "union_item" => {
                self.structure(node);
                UNKNOWN
            }
            "enum_item" => {
                self.enumeration(node);
                UNKNOWN
            }
            "trait_item" => {
                self.interface(node);
                UNKNOWN
            }
            "impl_item" => {
                self.implementation(node);
                UNKNOWN
            }
            "function_item" | "function_signature_item" => {
                self.function(node);
                UNKNOWN
            }
            "const_item" | "static_item" => {
                if let Some(name) = field(node, "name") {
                    let def = self.define(Kind::Const, name, node, node.end_byte());
                    let ty = field(node, "type").map_or(UNKNOWN, |t| self.type_of(t));
                    let outer = self.cx.cur.replace(def);
                    self.visit_field(node, "value");
                    self.cx.cur = outer;
                    self.cx.def_mut(def).ty = ty;
                    self.belong(def);
                }
                UNKNOWN
            }
            "type_item" | "associated_type" => {
                if let Some(name) = field(node, "name") {
                    let def = self.define(Kind::Type, name, node, node.end_byte());
                    let types = self.type_params.len();
                    self.type_parameters(node);
                    let ty = field(node, "type").map_or(UNKNOWN, |t| self.type_of(t));
                    self.type_params.truncate(types);
                    self.cx.def_mut(def).ty = ty;
                    self.belong(def);
                }
                UNKNOWN
            }
            "macro_definition" => {
                if let Some(name) = field(node, "name") {
                    let end = name.end_byte();
                    let def = self.cx.define(Kind::Macro, name, node);
                    self.cx.sign(def, node, end);
                    self.cx.flag(def, flag::EXPORTED);
                    let outer = self.cx.cur.replace(def);
                    for rule in children(node) {
                        if let Some(right) = field(rule, "right") {
                            self.token_tree(right);
                        }
                    }
                    self.cx.cur = outer;
                }
                UNKNOWN
            }
            "foreign_mod_item" | "declaration_list" | "source_file" => {
                self.items(field(node, "body").unwrap_or(node));
                UNKNOWN
            }
            "attribute_item"
            | "inner_attribute_item"
            | "extern_crate_declaration"
            | "visibility_modifier"
            | "lifetime"
            | "label"
            | "empty_statement" => UNKNOWN,

            // Names and paths.
            "identifier" | "shorthand_field_identifier" => self.cx.use_name(node, kind, args),
            "self" => self.own.map_or(UNKNOWN, |own| own.1),
            "scoped_identifier" => self.path(node, kind, args),
            "generic_function" => {
                let callee =
                    field(node, "function").map_or(UNKNOWN, |f| self.visit_as(f, kind, args));
                let types = field(node, "type_arguments")
                    .map(|t| self.type_args(t))
                    .unwrap_or_default();
                self.cx.wrap(callee, |c| Ty::Applied(c, types.into()))
            }
            "field_expression" => {
                let object = self.visit_field(node, "value");
                match field(node, "field") {
                    Some(name) => self.cx.use_attr(object, name, kind, args),
                    None => UNKNOWN,
                }
            }

            // Expressions.
            "call_expression" => self.call(node),
            "macro_invocation" => {
                endpoints::rust_macro(self.cx, node);
                if let Some(name) = field(node, "macro") {
                    self.visit_as(name, RefKind::Call, NO_ARGS);
                }
                match child_of(node, "token_tree") {
                    Some(tokens) => self.macro_input(tokens),
                    None => UNKNOWN,
                }
            }
            "struct_expression" => {
                let ty = field(node, "name").map_or(UNKNOWN, |n| self.type_of(n));
                let class = match *self.cx.ty_of(ty) {
                    Ty::Inst(class) => class,
                    _ => ty,
                };
                for item in field(node, "body").map(children).unwrap_or_default() {
                    match item.kind() {
                        "field_initializer" => {
                            self.visit_field(item, "value");
                            if let Some(name) = field(item, "field") {
                                self.part(class, name);
                            }
                        }
                        "shorthand_field_initializer" => {
                            if let Some(name) = children(item).last() {
                                self.visit(*name);
                                self.part(class, *name);
                            }
                        }
                        _ => self.visit_all(item),
                    }
                }
                ty
            }
            "closure_expression" => self.closure(node, &[]),
            "try_expression" | "await_expression" => {
                let ty = children(node).first().map_or(UNKNOWN, |c| self.visit(*c));
                self.cx.wrap(ty, Ty::Unwrap)
            }
            "reference_expression" => self.visit_field(node, "value"),
            "unary_expression" => {
                let ty = children(node).last().map_or(UNKNOWN, |c| self.visit(*c));
                if self.cx.text(node).starts_with('*') {
                    ty
                } else {
                    EXTERNAL
                }
            }
            "parenthesized_expression" => {
                children(node).first().map_or(UNKNOWN, |c| self.visit(*c))
            }
            "binary_expression" | "compound_assignment_expr" => {
                self.visit_all(node);
                EXTERNAL
            }
            "assignment_expression" => {
                self.visit_all(node);
                NOTHING
            }
            "type_cast_expression" => {
                self.visit_field(node, "value");
                field(node, "type").map_or(UNKNOWN, |t| self.type_of(t))
            }
            "tuple_expression" => {
                let parts: Vec<TyId> = children(node).iter().map(|c| self.visit(*c)).collect();
                self.cx.ty(Ty::Tuple(parts.into()))
            }
            "array_expression" => {
                let parts: Vec<TyId> = children(node).iter().map(|c| self.visit(*c)).collect();
                let item = self.cx.union(parts);
                self.cx.seq(item)
            }
            "index_expression" => {
                let parts: Vec<TyId> = children(node).iter().map(|c| self.visit(*c)).collect();
                let object = parts.first().copied().unwrap_or(UNKNOWN);
                self.cx.wrap(object, Ty::Index)
            }
            "return_expression" | "break_expression" | "continue_expression" => {
                self.visit_all(node);
                NOTHING
            }
            "string_literal" | "raw_string_literal" | "char_literal" | "integer_literal"
            | "float_literal" | "boolean_literal" | "unit_expression" => EXTERNAL,

            // Control flow.
            "block" | "unsafe_block" | "async_block" | "const_block" => self.block(node),
            "let_declaration" => {
                let declared = field(node, "type").map(|t| self.type_of(t));
                let value = self.visit_field(node, "value");
                self.visit_field(node, "alternative");
                if let Some(pattern) = field(node, "pattern") {
                    self.bind(pattern, declared.unwrap_or(value));
                }
                UNKNOWN
            }
            "let_condition" => {
                let value = self.visit_field(node, "value");
                if let Some(pattern) = field(node, "pattern") {
                    self.bind(pattern, value);
                }
                UNKNOWN
            }
            "if_expression" => {
                self.cx.enter_block();
                self.visit_field(node, "condition");
                let yes = self.visit_field(node, "consequence");
                self.cx.leave_block();
                let no = field(node, "alternative").map_or(NOTHING, |n| self.visit(n));
                self.cx.union([yes, no])
            }
            "else_clause" => children(node).first().map_or(NOTHING, |c| self.visit(*c)),
            "while_expression" => {
                self.cx.enter_block();
                self.visit_field(node, "condition");
                self.visit_field(node, "body");
                self.cx.leave_block();
                NOTHING
            }
            "for_expression" => {
                let source = self.visit_field(node, "value");
                let item = self.cx.wrap(source, Ty::Elem);
                self.cx.enter_block();
                if let Some(pattern) = field(node, "pattern") {
                    self.bind(pattern, item);
                }
                self.visit_field(node, "body");
                self.cx.leave_block();
                NOTHING
            }
            "match_expression" => {
                let value = self.visit_field(node, "value");
                let mut out = Vec::new();
                for arm in field(node, "body").map(children).unwrap_or_default() {
                    if arm.kind() != "match_arm" {
                        continue;
                    }
                    self.cx.enter_block();
                    if let Some(pattern) = field(arm, "pattern") {
                        for (i, part) in children(pattern).into_iter().enumerate() {
                            if i == 0 {
                                self.bind(part, value);
                            } else {
                                self.visit(part);
                            }
                        }
                    }
                    out.push(self.visit_field(arm, "value"));
                    self.cx.leave_block();
                }
                self.cx.union(out)
            }
            k if k.ends_with("_type") || k == "type_identifier" || k == "type_arguments" => {
                self.type_of(node)
            }
            _ => {
                self.visit_all(node);
                UNKNOWN
            }
        }
    }

    fn block(&mut self, node: Node<'t>) -> TyId {
        self.cx.enter_block();
        let items = children(node);
        let hoisted_ids = self.hoist(&items);
        let mut last = NOTHING;
        for child in items {
            last = match child.kind() {
                "expression_statement" => {
                    self.visit_all(child);
                    NOTHING
                }
                "attribute_item" => NOTHING,
                "block" if node.kind() != "block" => self.visit(child),
                _ => self.visit(child),
            };
        }
        for id in hoisted_ids {
            self.hoisted.remove(&id);
        }
        self.cx.leave_block();
        last
    }

    /// Pre-declares items in a block so uses above them resolve to the inner item.
    fn hoist(&mut self, items: &[Node<'t>]) -> Vec<usize> {
        let mut ids = Vec::new();
        for &child in items {
            let kind = match child.kind() {
                "function_item" => Kind::Function,
                "struct_item" | "union_item" => Kind::Struct,
                "enum_item" => Kind::Enum,
                "trait_item" => Kind::Trait,
                "type_item" => Kind::Type,
                "const_item" | "static_item" => Kind::Const,
                "mod_item" => Kind::Module,
                _ => continue,
            };
            if let Some(name) = field(child, "name") {
                let def = self.cx.define(kind, name, child);
                let sym = self.cx.node_sym(name);
                let ty = self.cx.ty(Ty::Def(def));
                self.cx.declare(sym, ty);
                self.hoisted.insert(child.id(), def);
                ids.push(child.id());
            }
        }
        if self.cx.in_function() {
            for &child in items {
                if child.kind() == "use_declaration"
                    && let Some(argument) = field(child, "argument")
                {
                    self.import(argument, None);
                    self.hoisted.insert(child.id(), u32::MAX);
                    ids.push(child.id());
                }
            }
        }
        ids
    }

    fn module(&mut self, node: Node<'t>) {
        let Some(name) = field(node, "name") else {
            return;
        };
        let body = field(node, "body");
        let end = body.map_or(node.end_byte(), |b| b.start_byte());
        let def = self.define(Kind::Module, name, node, end);
        let Some(body) = body else {
            self.cx.flag(def, flag::DECL);
            return;
        };
        let (cur, encl) = (self.cx.cur, self.cx.encl);
        (self.cx.cur, self.cx.encl) = (Some(def), def + 1);
        self.items(body);
        (self.cx.cur, self.cx.encl) = (cur, encl);
    }

    /// Records each name that one branch of a `use` brings in.
    fn import(&mut self, node: Node<'t>, prefix: Option<TyId>) {
        if self.cx.depth >= MAX_DEPTH {
            return;
        }
        self.cx.depth += 1;
        match node.kind() {
            "identifier" | "self" | "super" | "crate" | "scoped_identifier" => {
                let ty = self.use_path(node, prefix);
                let name = field(node, "name").unwrap_or(node);
                let sym = match (node.kind(), prefix.map(|p| self.cx.ty_of(p).clone())) {
                    // `use a::b::{self}` binds `b`.
                    ("self", Some(Ty::Name(sym, _) | Ty::Attr(_, sym))) => sym,
                    _ => self.cx.node_sym(name),
                };
                self.add_import(name, What::Path(ty), sym);
            }
            "use_as_clause" => {
                let path = field(node, "path");
                let ty = path.map_or(UNKNOWN, |p| self.use_path(p, prefix));
                if let Some(alias) = field(node, "alias") {
                    let sym = self.cx.node_sym(alias);
                    self.add_import(path.unwrap_or(node), What::Path(ty), sym);
                }
            }
            "use_wildcard" => {
                let parts = children(node);
                let ty = parts.first().map(|p| self.use_path(*p, prefix)).or(prefix);
                if let Some(ty) = ty {
                    let star = self.cx.sym("*");
                    self.add_import(node, What::Glob(ty), star);
                }
            }
            "scoped_use_list" => {
                let ty = field(node, "path").map(|p| self.use_path(p, prefix));
                if let Some(list) = field(node, "list") {
                    self.import(list, ty.or(prefix));
                }
            }
            "use_list" => {
                for item in children(node) {
                    self.import(item, prefix);
                }
            }
            _ => {}
        }
        self.cx.depth -= 1;
    }

    /// Value of a path in a `use`, without treating its parts as uses.
    fn use_path(&mut self, mut node: Node<'t>, prefix: Option<TyId>) -> TyId {
        let mut parts = Vec::new();
        while node.kind() == "scoped_identifier" {
            let (Some(path), Some(name)) = (field(node, "path"), field(node, "name")) else {
                return UNKNOWN;
            };
            parts.push(name);
            node = path;
        }
        let sym = self.cx.node_sym(node);
        let mut ty = match prefix {
            Some(object) if node.kind() == "self" => object,
            Some(object) => self.cx.attr(object, sym),
            None => self.cx.ty(Ty::Name(sym, self.cx.encl)),
        };
        for part in parts.into_iter().rev() {
            let sym = self.cx.node_sym(part);
            ty = self.cx.attr(ty, sym);
        }
        ty
    }

    fn add_import(&mut self, node: Node<'t>, what: What, alias: Sym) {
        let index = self.cx.imports.len() as u32;
        let module = self.cx.sym("");
        let local = self.cx.in_function();
        self.cx.imports.push(Import {
            module,
            level: 0,
            what,
            alias,
            encl: self.cx.encl,
            local,
            reexport: false,
            binds: true,
            line: line_of(node),
        });
        let ty = self.cx.ty(Ty::Import(index));
        if let What::Path(path) = what
            && let Ty::Name(sym, _) | Ty::Attr(_, sym) = *self.cx.ty_of(path)
        {
            self.cx.refer(sym, ty, RefKind::Import, node, NO_ARGS);
        }
        if local && !what.is_star() {
            self.cx.declare(alias, ty);
        }
    }

    fn structure(&mut self, node: Node<'t>) {
        let Some(name) = field(node, "name") else {
            return;
        };
        let body = field(node, "body");
        let end = match body {
            Some(b) if b.kind() == "field_declaration_list" => b.start_byte(),
            _ => node.end_byte(),
        };
        let def = self.define(Kind::Struct, name, node, end);
        let types = self.type_params.len();
        self.cx.def_mut(def).type_params = self.type_parameters(node);
        let cur = self.cx.cur.replace(def);
        if let Some(body) = body {
            self.struct_fields(body);
        }
        self.cx.cur = cur;
        self.type_params.truncate(types);
    }

    /// Fields of a struct or enum variant; unnamed ones are called 0, 1, ...
    fn struct_fields(&mut self, body: Node<'t>) {
        if body.kind() == "ordered_field_declaration_list" {
            for (i, ty_node) in fields(body, "type").into_iter().enumerate() {
                let sym = self.cx.sym(&i.to_string());
                let def = self.cx.define_as(Kind::Field, sym, ty_node, ty_node);
                self.cx.sign(def, ty_node, ty_node.end_byte());
                let ty = self.type_of(ty_node);
                self.cx.def_mut(def).ty = ty;
            }
            return;
        }
        for item in children(body) {
            let (Some(name), Some(ty_node)) = (field(item, "name"), field(item, "type")) else {
                continue;
            };
            let def = self.cx.define(Kind::Field, name, item);
            self.cx.sign(def, item, item.end_byte());
            let ty = self.type_of(ty_node);
            self.cx.def_mut(def).ty = ty;
        }
    }

    fn enumeration(&mut self, node: Node<'t>) {
        let (Some(name), Some(body)) = (field(node, "name"), field(node, "body")) else {
            return;
        };
        let def = self.define(Kind::Enum, name, node, body.start_byte());
        let types = self.type_params.len();
        self.type_parameters(node);
        let cur = self.cx.cur.replace(def);
        let ty = self.cx.ty(Ty::SelfInst(def));
        for variant in children(body) {
            let Some(name) = field(variant, "name") else {
                continue;
            };
            let item = self.cx.define(Kind::Member, name, variant);
            self.cx.sign(item, variant, variant.end_byte());
            self.cx.def_mut(item).ty = ty;
            if let Some(body) = field(variant, "body") {
                let outer = self.cx.cur.replace(item);
                self.struct_fields(body);
                self.cx.cur = outer;
            }
        }
        self.cx.cur = cur;
        self.type_params.truncate(types);
    }

    fn interface(&mut self, node: Node<'t>) {
        let (Some(name), Some(body)) = (field(node, "name"), field(node, "body")) else {
            return;
        };
        let def = self.define(Kind::Trait, name, node, body.start_byte());
        let types = self.type_params.len();
        self.type_parameters(node);
        let mut bases = Vec::new();
        for bound in field(node, "bounds").map(children).unwrap_or_default() {
            let first = self.cx.refs.len();
            bases.push(self.type_of(bound));
            if let Some(r) = self.cx.refs.get_mut(first) {
                r.kind = RefKind::Inherit;
            }
        }
        self.cx.def_mut(def).bases = bases;
        let class = self.cx.ty(Ty::SelfClass(def));
        let value = self.cx.ty(Ty::SelfInst(def));
        let own = self.own.replace((class, value));
        let outer_trait = std::mem::replace(&mut self.impl_trait, UNKNOWN);
        let cur = self.cx.cur.replace(def);
        self.items(body);
        self.cx.cur = cur;
        self.impl_trait = outer_trait;
        self.own = own;
        self.type_params.truncate(types);
    }

    fn implementation(&mut self, node: Node<'t>) {
        let types = self.type_params.len();
        self.type_parameters(node);
        let own = field(node, "type").map_or(UNKNOWN, |t| self.type_of(t));
        let class = match *self.cx.ty_of(own) {
            Ty::Inst(class) => class,
            Ty::Applied(..) => own,
            Ty::Param(_, bound) if bound != UNKNOWN => match *self.cx.ty_of(bound) {
                Ty::Inst(class) => class,
                _ => bound,
            },
            _ => UNKNOWN,
        };
        let trait_ty = if let Some(interface) = field(node, "trait") {
            let first = self.cx.refs.len();
            let ty = self.type_of(interface);
            if let Some(r) = self.cx.refs.get_mut(first) {
                r.kind = RefKind::Inherit;
            }
            if class != UNKNOWN {
                self.cx.impls.push((class, ty));
            }
            ty
        } else {
            UNKNOWN
        };
        let outer = self.own.replace((class, own));
        let outer_trait = std::mem::replace(&mut self.impl_trait, trait_ty);
        if let Some(body) = field(node, "body") {
            self.items(body);
        }
        self.impl_trait = outer_trait;
        self.own = outer;
        self.type_params.truncate(types);
    }

    /// Ties an item written in an `impl` to its type. Items of a trait are
    /// already inside it.
    fn belong(&mut self, def: u32) {
        let in_trait = self
            .cx
            .cur
            .is_some_and(|c| self.cx.defs[c as usize].kind == Kind::Trait);
        if let Some((class, _)) = self.own
            && !in_trait
            && self.cx.at_top()
        {
            let d = self.cx.def_mut(def);
            d.owner = Some(class);
            if self.impl_trait != UNKNOWN {
                d.decorated = self.impl_trait;
            }
        }
    }

    fn function(&mut self, node: Node<'t>) {
        let Some(name) = field(node, "name") else {
            return;
        };
        let body = field(node, "body");
        let nested = !self.cx.at_top();
        let kind = match self.own {
            Some(_) if !nested => Kind::Method,
            _ => Kind::Function,
        };
        let end = body.map_or(node.end_byte(), |b| b.start_byte());
        let def = self.define(kind, name, node, end);
        self.belong(def);
        if self.in_tests {
            self.cx.flag(def, flag::TEST);
        }
        if body.is_none() {
            self.cx.flag(def, flag::DECL);
        }
        let types = self.type_params.len();
        let own_types = self.type_parameters(node);
        let cur = self.cx.cur.replace(def);
        self.cx.enter_function();
        let mut params = Vec::new();
        for param in field(node, "parameters").map(children).unwrap_or_default() {
            if param.kind() != "parameter" {
                continue;
            }
            let ty = field(param, "type").map_or(UNKNOWN, |t| self.type_of(t));
            params.push(ty);
            if let Some(pattern) = field(param, "pattern") {
                self.bind(pattern, ty);
            }
        }
        let ret = field(node, "return_type").map_or(NOTHING, |t| self.type_of(t));
        if let Some(body) = body {
            self.visit(body);
        }
        self.cx.leave_function();
        self.cx.cur = cur;
        self.type_params.truncate(types);
        let d = self.cx.def_mut(def);
        d.params = params;
        d.ty = ret;
        d.type_params = own_types;
    }

    fn type_parameters(&mut self, node: Node<'t>) -> Vec<TyId> {
        let mut out = Vec::new();
        let first = self.type_params.len();
        for param in field(node, "type_parameters")
            .map(children)
            .unwrap_or_default()
        {
            let name = field(param, "name").or_else(|| field(param, "left"));
            let name = name.or((param.kind() == "type_identifier").then_some(param));
            let Some(name) = name.filter(|n| n.kind() == "type_identifier") else {
                continue;
            };
            let sym = self.cx.node_sym(name);
            self.type_params.push((sym, UNKNOWN));
            let slot = self.type_params.len() - 1;
            let bound = field(param, "bounds").map_or(UNKNOWN, |b| self.bounds(b));
            let ty = self.cx.ty(Ty::Param(sym, bound));
            self.type_params[slot].1 = ty;
            out.push(ty);
        }
        if let Some(clause) = child_of(node, "where_clause") {
            for predicate in children(clause) {
                let left = field(predicate, "left");
                let bound = field(predicate, "bounds").map_or(UNKNOWN, |b| self.bounds(b));
                let Some(left) = left else { continue };
                let sym = self.cx.node_sym(left);
                let slot = (first..self.type_params.len()).find(|i| self.type_params[*i].0 == sym);
                if let Some(slot) = slot {
                    let ty = self.cx.ty(Ty::Param(sym, bound));
                    let old = std::mem::replace(&mut self.type_params[slot].1, ty);
                    out.iter_mut().filter(|t| **t == old).for_each(|t| *t = ty);
                }
            }
        }
        out
    }

    fn bounds(&mut self, node: Node<'t>) -> TyId {
        let parts: Vec<TyId> = children(node)
            .iter()
            .filter(|b| b.kind() != "lifetime")
            .map(|b| self.type_of(*b))
            .collect();
        match self.cx.union(parts) {
            NOTHING | EXTERNAL => UNKNOWN,
            ty => ty,
        }
    }

    fn path(&mut self, node: Node<'t>, kind: RefKind, args: u8) -> TyId {
        let Some(name) = field(node, "name") else {
            return UNKNOWN;
        };
        let Some(path) = field(node, "path") else {
            return self.cx.use_name(name, kind, args);
        };
        let object = self.path_head(path);
        self.cx.use_attr(object, name, kind, args)
    }

    /// The part of a path before `::`, which names a module or type.
    fn path_head(&mut self, node: Node<'t>) -> TyId {
        match node.kind() {
            "self" | "super" | "crate" => {
                let encl = self.cx.encl;
                let sym = self.cx.node_sym(node);
                self.cx.ty(Ty::Name(sym, encl))
            }
            "identifier" | "type_identifier" => {
                if self.cx.text(node) == "Self" {
                    return self.own.map_or(UNKNOWN, |own| own.0);
                }
                let sym = self.cx.node_sym(node);
                if let Some((_, ty)) = self.type_params.iter().rev().find(|(s, _)| *s == sym) {
                    return *ty;
                }
                // A variable of the same name is not what a path starts with.
                let local = self.cx.local(sym);
                let is_item =
                    local.is_some_and(|ty| matches!(self.cx.ty_of(ty), Ty::Def(_) | Ty::Import(_)));
                if local.is_none() || is_item {
                    return self.cx.use_name(node, RefKind::Type, NO_ARGS);
                }
                let encl = self.cx.encl;
                let ty = self.cx.ty(Ty::Name(sym, encl));
                self.cx.refer(sym, ty, RefKind::Type, node, NO_ARGS);
                ty
            }
            "scoped_identifier" | "scoped_type_identifier" => {
                self.path(node, RefKind::Type, NO_ARGS)
            }
            "generic_type"
            | "generic_type_with_turbofish"
            | "bracketed_type"
            | "qualified_type" => {
                let ty = self.type_of(node);
                match *self.cx.ty_of(ty) {
                    Ty::Inst(class) => class,
                    _ => ty,
                }
            }
            _ => self.visit(node),
        }
    }

    fn call(&mut self, node: Node<'t>) -> TyId {
        let Some(function) = field(node, "function") else {
            return UNKNOWN;
        };
        let args = field(node, "arguments").map(children).unwrap_or_default();
        let callee = self.visit_as(function, RefKind::Call, args.len().min(254) as u8);
        let mut values = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            values.push(if arg.kind() == "closure_expression" {
                let hints: Vec<TyId> = (0..4)
                    .map(|param| {
                        self.cx.wrap(callee, |callee| Ty::ArgOf {
                            callee,
                            arg: i.min(254) as u8,
                            param,
                        })
                    })
                    .collect();
                self.closure(*arg, &hints)
            } else {
                self.visit(*arg)
            });
        }
        endpoints::rust_call(self.cx, node, callee, &args);
        let first = values.first().copied().unwrap_or(UNKNOWN);
        match self.cx.text(function) {
            // Wrapping does not change what is inside.
            "Some" | "Ok" => self.cx.seq(first),
            "Err" => EXTERNAL,
            "Box::new" | "Arc::new" | "Rc::new" | "Arc::clone" | "Rc::clone" | "Box::pin"
            | "Pin::new" | "Cow::Owned" | "Cow::Borrowed" => first,
            "RefCell::new" | "Mutex::new" | "RwLock::new" | "Cell::new" => self.cx.seq(first),
            _ => self.cx.call_with(callee, &values),
        }
    }

    fn closure(&mut self, node: Node<'t>, hints: &[TyId]) -> TyId {
        self.cx.enter_function();
        let mut params = Vec::new();
        for (i, param) in field(node, "parameters")
            .map(children)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
        {
            let declared = field(param, "type").map(|t| self.type_of(t));
            let ty = declared.or(hints.get(i).copied()).unwrap_or(UNKNOWN);
            self.bind(field(param, "pattern").unwrap_or(param), ty);
            params.push(ty);
        }
        let declared = field(node, "return_type").map(|t| self.type_of(t));
        let value = self.visit_field(node, "body");
        self.cx.leave_function();
        self.cx.ty(Ty::Fn(params.into(), declared.unwrap_or(value)))
    }

    /// A named or numbered piece of a struct or enum variant.
    fn part(&mut self, class: TyId, name: Node<'t>) -> TyId {
        let sym = self.cx.node_sym(name);
        let ty = self.cx.wrap(class, |c| Ty::Part(c, sym));
        if ty != UNKNOWN {
            self.cx.refer(sym, ty, RefKind::Value, name, NO_ARGS);
        }
        ty
    }

    /// Gives the names in a pattern their share of `ty`.
    fn bind(&mut self, pattern: Node<'t>, ty: TyId) {
        if self.cx.depth >= MAX_DEPTH {
            return;
        }
        self.cx.depth += 1;
        self.bind_inner(pattern, ty);
        self.cx.depth -= 1;
    }

    fn bind_inner(&mut self, pattern: Node<'t>, ty: TyId) {
        match pattern.kind() {
            "identifier" => {
                let text = self.cx.text(pattern);
                if text.starts_with(char::is_uppercase) {
                    // A constant or variant, not a new name.
                    self.cx.use_name(pattern, RefKind::Value, NO_ARGS);
                    return;
                }
                let sym = self.cx.node_sym(pattern);
                self.cx.declare(sym, ty);
            }
            "scoped_identifier" => {
                self.path(pattern, RefKind::Value, NO_ARGS);
            }
            "tuple_struct_pattern" => {
                let class = field(pattern, "type");
                let name = class.map_or("", |c| self.cx.text(c));
                let nodes = tuple_parts(pattern);
                let parts = nodes.into_iter().skip(1);
                match name {
                    "Some" | "Ok" => {
                        let inner = self.cx.wrap(ty, Ty::Unwrap);
                        parts.for_each(|p| self.bind(p, inner));
                    }
                    "Err" | "None" => parts.for_each(|p| self.bind(p, UNKNOWN)),
                    _ => {
                        let class = class.map_or(UNKNOWN, |c| match c.kind() {
                            "identifier" => self.cx.use_name(c, RefKind::Value, NO_ARGS),
                            _ => self.path(c, RefKind::Value, NO_ARGS),
                        });
                        for (i, part) in parts.enumerate() {
                            let sym = self.cx.sym(&i.to_string());
                            let ty = self.cx.wrap(class, |c| Ty::Part(c, sym));
                            self.bind(part, ty);
                        }
                    }
                }
            }
            "struct_pattern" => {
                let class = field(pattern, "type").map_or(UNKNOWN, |c| self.type_of(c));
                let class = match *self.cx.ty_of(class) {
                    Ty::Inst(class) => class,
                    _ => class,
                };
                for part in children(pattern) {
                    if part.kind() != "field_pattern" {
                        continue;
                    }
                    let Some(name) = field(part, "name") else {
                        continue;
                    };
                    let ty = self.part(class, name);
                    match field(part, "pattern") {
                        Some(inner) => self.bind(inner, ty),
                        None => {
                            let sym = self.cx.node_sym(name);
                            self.cx.declare(sym, ty);
                        }
                    }
                }
            }
            "tuple_pattern" => {
                for (i, part) in tuple_parts(pattern).into_iter().enumerate() {
                    let item = self.cx.wrap(ty, |t| Ty::Nth(t, i.min(255) as u8));
                    self.bind(part, item);
                }
            }
            "slice_pattern" => {
                let item = self.cx.wrap(ty, Ty::Elem);
                for part in children(pattern) {
                    self.bind(part, item);
                }
            }
            "captured_pattern" => {
                for part in children(pattern) {
                    self.bind(part, ty);
                }
            }
            "ref_pattern" | "mut_pattern" | "reference_pattern" | "or_pattern" => {
                for part in children(pattern) {
                    if part.kind() != "mutable_specifier" {
                        self.bind(part, ty);
                    }
                }
            }
            _ => {}
        }
    }

    fn type_args(&mut self, node: Node<'t>) -> Vec<TyId> {
        children(node)
            .iter()
            .filter(|c| c.kind() != "lifetime")
            .map(|c| self.type_of(*c))
            .collect()
    }

    /// The value that something of this type holds.
    fn type_of(&mut self, node: Node<'t>) -> TyId {
        if self.cx.depth >= MAX_DEPTH {
            return UNKNOWN;
        }
        self.cx.depth += 1;
        let ty = self.type_inner(node);
        self.cx.depth -= 1;
        ty
    }

    fn type_inner(&mut self, node: Node<'t>) -> TyId {
        match node.kind() {
            "type_identifier" | "identifier" => {
                if self.cx.text(node) == "Self" {
                    return self.own.map_or(UNKNOWN, |own| own.1);
                }
                let sym = self.cx.node_sym(node);
                if let Some((_, ty)) = self.type_params.iter().rev().find(|(s, _)| *s == sym) {
                    return *ty;
                }
                let class = self.cx.use_name(node, RefKind::Type, NO_ARGS);
                self.cx.wrap(class, Ty::Inst)
            }
            "scoped_type_identifier" | "scoped_identifier" => {
                let class = self.path(node, RefKind::Type, NO_ARGS);
                self.cx.wrap(class, Ty::Inst)
            }
            "generic_type" | "generic_type_with_turbofish" => {
                let head = field(node, "type");
                let base = head.map_or(UNKNOWN, |t| self.type_of(t));
                let args = field(node, "type_arguments")
                    .map(|t| self.type_args(t))
                    .unwrap_or_default();
                let first = args.first().copied().unwrap_or(UNKNOWN);
                let name = head.map_or("", |h| self.cx.text(h));
                match name.rsplit("::").next().unwrap_or(name) {
                    n if CONTAINERS.contains(&n) => self.cx.seq(first),
                    n if MAPS.contains(&n) => {
                        let value = args.get(1).copied().unwrap_or(UNKNOWN);
                        self.cx.ty(Ty::Map(first, value))
                    }
                    "Iterator"
                    | "IntoIterator"
                    | "DoubleEndedIterator"
                    | "ExactSizeIterator"
                    | "Future"
                    | "Stream"
                    | "ParallelIterator" => self.cx.seq(first),
                    _ => self.cx.wrap(base, |b| Ty::Applied(b, args.into())),
                }
            }
            "type_binding" => field(node, "type").map_or(UNKNOWN, |t| self.type_of(t)),
            "reference_type" | "pointer_type" => {
                field(node, "type").map_or(UNKNOWN, |t| self.type_of(t))
            }
            "dynamic_type" | "abstract_type" => {
                field(node, "trait").map_or(UNKNOWN, |t| self.type_of(t))
            }
            "bracketed_type" | "parenthesized_type" => {
                children(node).first().map_or(UNKNOWN, |c| self.type_of(*c))
            }
            "bounded_type" => {
                let parts = self.type_args(node);
                self.cx.union(parts)
            }
            "qualified_type" => {
                let alias = field(node, "alias").map(|t| self.type_of(t));
                let ty = field(node, "type").map(|t| self.type_of(t));
                ty.or(alias).unwrap_or(UNKNOWN)
            }
            "tuple_type" => {
                let parts = self.type_args(node);
                self.cx.ty(Ty::Tuple(parts.into()))
            }
            "array_type" => {
                let item = field(node, "element").map_or(UNKNOWN, |e| self.type_of(e));
                if let Some(length) = field(node, "length") {
                    self.visit(length);
                }
                self.cx.seq(item)
            }
            "function_type" => {
                if let Some(interface) = field(node, "trait") {
                    self.type_of(interface);
                }
                let mut params = Vec::new();
                for param in field(node, "parameters").map(children).unwrap_or_default() {
                    let inner = field(param, "type").unwrap_or(param);
                    params.push(self.type_of(inner));
                }
                let ret = field(node, "return_type").map_or(NOTHING, |t| self.type_of(t));
                self.cx.ty(Ty::Fn(params.into(), ret))
            }
            "higher_ranked_trait_bound" => field(node, "type").map_or(UNKNOWN, |t| self.type_of(t)),
            "primitive_type" => EXTERNAL,
            "unit_type" | "never_type" => NOTHING,
            "lifetime" | "removed_trait_bound" => NOTHING,
            _ => {
                for child in children(node) {
                    self.type_of(child);
                }
                UNKNOWN
            }
        }
    }

    /// Macro input is only tokens, but most of it is ordinary code: items in
    /// braces, or expressions between commas.
    fn macro_input(&mut self, tree: Node<'t>) -> TyId {
        let text = self.cx.text(tree);
        let mut cursor = tree.walk();
        let parts: Vec<Node> = tree.children(&mut cursor).collect();
        let [_, inner @ .., _] = parts.as_slice() else {
            return UNKNOWN;
        };
        let separator = if text.starts_with('{') { "" } else { "," };
        let mut values = Vec::new();
        for piece in inner.split(|t| t.kind() == separator) {
            let (Some(first), Some(last)) = (piece.first(), piece.last()) else {
                continue;
            };
            if piece.len() == 1 && first.kind().ends_with("literal") {
                continue;
            }
            let range = Range {
                start_byte: first.start_byte(),
                end_byte: last.end_byte(),
                start_point: first.start_position(),
                end_point: last.end_position(),
            };
            let parsed = parse(Lang::Rust, self.cx.src, Some(range));
            match parsed.filter(|t| !is_broken(t.root_node())) {
                Some(parsed) if self.cx.at_top() => self.items(parsed.root_node()),
                Some(parsed) => {
                    for child in children(parsed.root_node()) {
                        match child.kind() {
                            "expression_statement" => {
                                for part in children(child) {
                                    values.push(self.visit(part));
                                }
                            }
                            _ => values.push(self.visit(child)),
                        }
                    }
                }
                None => self.tokens(piece),
            }
        }
        // `vec![a, b]`
        if text.starts_with('[') {
            let item = self.cx.union(values);
            return self.cx.seq(item);
        }
        UNKNOWN
    }

    fn token_tree(&mut self, tree: Node<'t>) {
        let mut cursor = tree.walk();
        let parts: Vec<Node> = tree.children(&mut cursor).collect();
        self.tokens(&parts);
    }

    /// Macro input is not parsed, so follow `a.b(c)` and `a::b` by their shape.
    fn tokens(&mut self, parts: &[Node<'t>]) {
        if self.cx.depth >= MAX_DEPTH {
            return;
        }
        self.cx.depth += 1;
        let mut value: Option<TyId> = None;
        let mut joined = "";
        // The name after `let`, until its value is known.
        let mut pending = None;
        for (i, part) in parts.iter().enumerate() {
            match part.kind() {
                "identifier" => {
                    let next = parts.get(i + 1);
                    let called = next.is_some_and(|n| {
                        n.kind() == "token_tree" && self.cx.text(*n).starts_with('(')
                    });
                    let kind = if called {
                        RefKind::Call
                    } else {
                        RefKind::Value
                    };
                    let is_path = next.is_some_and(|n| self.cx.text(*n) == "::");
                    let ty = match value {
                        Some(object) if !joined.is_empty() => {
                            self.cx.use_attr(object, *part, kind, NO_ARGS)
                        }
                        _ if is_path && !called => self.path_head(*part),
                        _ if i > 0 && matches!(self.cx.text(parts[i - 1]), "let" | "mut") => {
                            let sym = self.cx.node_sym(*part);
                            self.cx.declare(sym, UNKNOWN);
                            pending = Some(sym);
                            continue;
                        }
                        // A variable the macro was handed or made itself.
                        _ if next.is_some_and(|n| self.cx.text(*n) == ".") && {
                            let sym = self.cx.node_sym(*part);
                            self.cx.local(sym).is_none()
                                && self.cx.text(*part).starts_with(char::is_lowercase)
                        } =>
                        {
                            UNKNOWN
                        }
                        _ => self.cx.use_name(*part, kind, NO_ARGS),
                    };
                    value = Some(if called { self.cx.call(ty, &[]) } else { ty });
                    joined = "";
                }
                "self" => {
                    value = Some(self.own.map_or(UNKNOWN, |own| own.1));
                    joined = "";
                }
                "crate" | "super" => {
                    value = Some(self.path_head(*part));
                    joined = "";
                }
                _ if self.cx.text(*part) == "$crate" => {
                    let encl = self.cx.encl;
                    let sym = self.cx.sym("crate");
                    value = Some(self.cx.ty(Ty::Name(sym, encl)));
                    joined = "";
                }
                "token_tree" => {
                    self.token_tree(*part);
                    if !self.cx.text(*part).starts_with('(') {
                        value = None;
                    }
                }
                _ => match self.cx.text(*part) {
                    "." => joined = ".",
                    "::" => joined = "::",
                    ";" => {
                        if let (Some(sym), Some(ty)) = (pending.take(), value) {
                            self.cx.declare(sym, ty);
                        }
                        value = None;
                        joined = "";
                    }
                    _ => {
                        value = None;
                        joined = "";
                    }
                },
            }
        }
        self.cx.depth -= 1;
    }
}
