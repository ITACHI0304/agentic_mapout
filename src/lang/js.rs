//! JavaScript and TypeScript extraction.

use super::*;

/// Puts a semicolon between a member of an interface and a call signature on
/// the next line that starts with `<`, which the grammar would otherwise read
/// as one expression. It takes the place of a space, so nothing moves.
pub fn separated(text: &str) -> Cow<'_, str> {
    let mut marks = Vec::new();
    let mut ends_type = false;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let code = line.trim();
        let indent = line.len() - line.trim_start().len();
        if code.starts_with('<') && ends_type && indent > 0 {
            marks.push(offset + indent - 1);
        }
        let is_comment = code.starts_with("//") || code.starts_with('*') || code.starts_with("/*");
        if !code.is_empty() && !is_comment {
            ends_type = code.ends_with(['>', ']']) || code.ends_with(char::is_alphanumeric);
        }
        offset += line.len();
    }
    if marks.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = text.to_string();
    for at in marks {
        if out.as_bytes()[at] == b' ' || out.as_bytes()[at] == b'\t' {
            out.replace_range(at..=at, ";");
        }
    }
    Cow::Owned(out)
}

pub fn walk(cx: &mut Cx, root: Node) {
    let mut w = Walker {
        cx,
        class: None,
        this: UNKNOWN,
        type_params: Vec::new(),
        hoisted: FxHashMap::default(),
        assigned: FxHashMap::default(),
        anonymous: None,
        bound_this: None,
        expected: UNKNOWN,
        returns: UNKNOWN,
    };
    for child in children(root) {
        w.visit(child);
    }
}

struct Walker<'c, 's> {
    cx: &'c mut Cx<'s>,
    class: Option<u32>,
    this: TyId,
    /// Type parameters in scope, with what their constraint says.
    type_params: Vec<(Sym, TyId)>,
    /// Functions defined ahead of their statement, by node id.
    hoisted: FxHashMap<usize, u32>,
    /// Members added by assignment, as in `Foo.bar = ...`.
    assigned: FxHashMap<(TyId, Sym), u32>,
    /// Definition that the next object type or literal describes.
    anonymous: Option<u32>,
    /// What `this` is inside the next `function` expression.
    bound_this: Option<TyId>,
    /// Type that the next object or array literal is written to fit.
    expected: TyId,
    /// Declared return type of the function being walked.
    returns: TyId,
}

const SEQUENCES: &[&str] = &[
    "Array",
    "ReadonlyArray",
    "Promise",
    "PromiseLike",
    "Set",
    "ReadonlySet",
    "WeakSet",
    "Iterable",
    "Iterator",
    "IterableIterator",
    "AsyncIterable",
    "AsyncIterator",
    "Generator",
    "AsyncGenerator",
];
const MAPS: &[&str] = &["Map", "WeakMap", "ReadonlyMap", "Record"];
/// Utility types that keep the members of their first argument.
const SAME: &[&str] = &[
    "Readonly",
    "Partial",
    "Required",
    "NonNullable",
    "Awaited",
    "Omit",
    "Pick",
    "Extract",
    "Exclude",
];

fn is_function(node: Node) -> bool {
    matches!(
        node.kind(),
        "arrow_function" | "function_expression" | "generator_function" | "function"
    )
}

/// The expression inside parentheses, casts and assertions.
fn unwrapped(node: Node) -> Node {
    let mut node = node;
    while matches!(
        node.kind(),
        "parenthesized_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
    ) {
        match children(node).first() {
            Some(inner) => node = *inner,
            None => break,
        }
    }
    node
}

impl<'t> Walker<'_, '_> {
    fn visit(&mut self, node: Node<'t>) -> TyId {
        self.visit_as(node, RefKind::Value, NO_ARGS)
    }

    fn visit_as(&mut self, node: Node<'t>, kind: RefKind, args: u8) -> TyId {
        if self.cx.depth >= MAX_DEPTH {
            return UNKNOWN;
        }
        if !matches!(
            node.kind(),
            "object" | "array" | "parenthesized_expression" | "assignment_expression"
        ) {
            self.expected = UNKNOWN;
        }
        self.cx.depth += 1;
        let ty = self.visit_inner(node, kind, args);
        self.cx.depth -= 1;
        self.expected = UNKNOWN;
        ty
    }

    /// Visits a value written where `expected` is wanted.
    fn visit_for(&mut self, node: Node<'t>, expected: TyId) -> TyId {
        self.expected = expected;
        self.visit(node)
    }

    fn visit_all(&mut self, node: Node<'t>) {
        for child in children(node) {
            self.visit(child);
        }
    }

    fn visit_field(&mut self, node: Node<'t>, name: &str) -> TyId {
        field(node, name).map_or(UNKNOWN, |n| self.visit(n))
    }

    fn visit_inner(&mut self, node: Node<'t>, kind: RefKind, args: u8) -> TyId {
        match node.kind() {
            "import_statement" => {
                self.import(node);
                UNKNOWN
            }
            "export_statement" => {
                self.export(node);
                UNKNOWN
            }
            "class_declaration" | "abstract_class_declaration" | "class" => self.class(node, None),
            "function_declaration" | "generator_function_declaration" | "function_signature" => {
                if let Some(name) = field(node, "name") {
                    let def = self.function_def(name, node, node);
                    if node.kind() == "function_signature" {
                        self.cx.flag(def, flag::DECL);
                    }
                    self.function(node, Some(def), &[], UNKNOWN);
                }
                UNKNOWN
            }
            "interface_declaration" => {
                self.interface(node);
                UNKNOWN
            }
            "type_alias_declaration" => {
                self.alias(node);
                UNKNOWN
            }
            "enum_declaration" => {
                self.enumeration(node);
                UNKNOWN
            }
            "internal_module" | "module" => {
                self.namespace(node);
                UNKNOWN
            }
            "variable_declarator" => {
                self.declarator(node);
                UNKNOWN
            }
            "statement_block" | "switch_case" | "switch_default" => {
                self.cx.enter_block();
                self.hoist(node);
                self.visit_all(node);
                self.cx.leave_block();
                UNKNOWN
            }
            "if_statement" => {
                self.if_statement(node);
                UNKNOWN
            }
            "for_statement" => {
                self.cx.enter_block();
                self.visit_all(node);
                self.cx.leave_block();
                UNKNOWN
            }
            "for_in_statement" => {
                let source = self.visit_field(node, "right");
                let keys = child_of(node, "in").is_some();
                let item = if keys {
                    EXTERNAL
                } else {
                    self.cx.wrap(source, Ty::Elem)
                };
                self.cx.enter_block();
                if let Some(left) = field(node, "left") {
                    self.bind(left, item);
                }
                self.visit_field(node, "body");
                self.cx.leave_block();
                UNKNOWN
            }
            "catch_clause" => {
                self.cx.enter_block();
                if let Some(param) = field(node, "parameter") {
                    self.bind(param, UNKNOWN);
                }
                self.visit_field(node, "body");
                self.cx.leave_block();
                UNKNOWN
            }
            "return_statement" => {
                let returns = self.returns;
                let ty = children(node)
                    .first()
                    .map_or(NOTHING, |c| self.visit_for(*c, returns));
                self.cx.top().returns.push(ty);
                UNKNOWN
            }
            "labeled_statement" => self.visit_field(node, "body"),
            "break_statement" | "continue_statement" => UNKNOWN,

            "identifier" | "shorthand_property_identifier" => self.cx.use_name(node, kind, args),
            "this" => self.this,
            "super" => match self.class {
                Some(class) => self.cx.ty(Ty::Super(class)),
                None => UNKNOWN,
            },
            "member_expression" => {
                endpoints::js_member(self.cx, node);
                let object = self.visit_field(node, "object");
                let Some(name) = field(node, "property") else {
                    return UNKNOWN;
                };
                let ty = self.cx.use_attr(object, name, kind, args);
                self.cx.narrowed(node).unwrap_or(ty)
            }
            "nested_identifier" => {
                let parts = children(node);
                let [object, name] = parts.as_slice() else {
                    return UNKNOWN;
                };
                let object = self.visit(*object);
                self.cx.use_attr(object, *name, kind, args)
            }
            "subscript_expression" => {
                let object = self.visit_field(node, "object");
                endpoints::js_subscript(self.cx, node);
                if let Some(index) = field(node, "index") {
                    self.visit(index);
                    if index.kind() == "string"
                        && let Some(key) = literal(self.cx.text(index))
                    {
                        let key = self.cx.sym(key);
                        return self.cx.attr(object, key);
                    }
                }
                self.cx.wrap(object, Ty::Index)
            }
            "call_expression" => self.call(node),
            "new_expression" => {
                let count = field(node, "arguments").map_or(0, |a| children(a).len());
                let class = field(node, "constructor").map_or(UNKNOWN, |c| {
                    self.visit_as(c, RefKind::Call, count.min(254) as u8)
                });
                let types = field(node, "type_arguments").map(|t| self.type_args(t));
                let args = field(node, "arguments")
                    .map(|a| self.arguments(a, class))
                    .unwrap_or_default();
                let name = field(node, "constructor").map_or("", |c| self.cx.text(c));
                let first = types.as_ref().and_then(|t| t.first().copied());
                if SEQUENCES.contains(&name) {
                    return self.cx.seq(first.unwrap_or(UNKNOWN));
                }
                if MAPS.contains(&name) {
                    let value = types.and_then(|t| t.get(1).copied()).unwrap_or(UNKNOWN);
                    return self.cx.ty(Ty::Map(first.unwrap_or(UNKNOWN), value));
                }
                let result = self.cx.call(class, &args);
                match types {
                    Some(types) => self.cx.wrap(result, |v| Ty::Applied(v, types.into())),
                    None => result,
                }
            }
            "assignment_expression" => self.assignment(node),
            "augmented_assignment_expression" => {
                self.visit_field(node, "right");
                self.visit_field(node, "left")
            }
            "await_expression" => {
                let ty = children(node).first().map_or(UNKNOWN, |c| self.visit(*c));
                self.cx.wrap(ty, Ty::Unwrap)
            }
            "yield_expression" => {
                let ty = children(node).first().map_or(NOTHING, |c| self.visit(*c));
                self.cx.top().yields.push(ty);
                UNKNOWN
            }
            "as_expression" | "satisfies_expression" => {
                let parts = children(node);
                let written = parts.get(1).map_or(UNKNOWN, |ty| self.type_of(*ty));
                let value = parts
                    .first()
                    .map_or(UNKNOWN, |v| self.visit_for(*v, written));
                match parts.get(1) {
                    Some(_) if node.kind() == "as_expression" => written,
                    _ => value,
                }
            }
            "type_assertion" => {
                let parts = children(node);
                let ty = parts.first().map(|t| self.type_args(*t));
                if let Some(value) = parts.get(1) {
                    self.visit(*value);
                }
                ty.and_then(|t| t.first().copied()).unwrap_or(UNKNOWN)
            }
            "parenthesized_expression" | "non_null_expression" => {
                let mut ty = UNKNOWN;
                for child in children(node) {
                    ty = self.visit(child);
                }
                ty
            }
            "sequence_expression" => {
                let mut ty = UNKNOWN;
                for child in children(node) {
                    ty = self.visit(child);
                }
                ty
            }
            "ternary_expression" => {
                let condition = field(node, "condition");
                self.visit_field(node, "condition");
                let before = self.cx.snapshot();
                if let Some(c) = condition {
                    self.narrow(c, true);
                }
                let yes = self.visit_field(node, "consequence");
                self.cx.restore(before);
                let no = self.visit_field(node, "alternative");
                self.cx.union([yes, no])
            }
            "binary_expression" => {
                let operator = field(node, "operator").map_or("", |o| self.cx.text(o));
                let left = self.visit_field(node, "left");
                let right = if matches!(operator, "&&" | "||" | "??") {
                    let before = self.cx.snapshot();
                    if operator == "&&"
                        && let Some(l) = field(node, "left")
                    {
                        self.narrow(l, true);
                    }
                    let right = self.visit_field(node, "right");
                    self.cx.restore(before);
                    right
                } else {
                    self.visit_field(node, "right")
                };
                match operator {
                    "||" | "??" => self.cx.union([left, right]),
                    "&&" => right,
                    _ => EXTERNAL,
                }
            }
            "unary_expression" | "update_expression" => {
                self.visit_all(node);
                EXTERNAL
            }
            "string" | "number" | "regex" | "true" | "false" => EXTERNAL,
            "null" | "undefined" => NOTHING,
            "template_string" => {
                self.visit_all(node);
                EXTERNAL
            }
            "array" => {
                let wanted = self.cx.wrap(self.expected, Ty::Index);
                let parts: Vec<TyId> = children(node)
                    .iter()
                    .map(|c| self.visit_for(*c, wanted))
                    .collect();
                let item = self.cx.union(parts);
                self.cx.seq(item)
            }
            "spread_element" => {
                let ty = children(node).first().map_or(UNKNOWN, |c| self.visit(*c));
                self.cx.wrap(ty, Ty::Elem)
            }
            "object" => self.object(node),
            "arrow_function" | "function_expression" | "generator_function" => {
                self.function(node, None, &[], UNKNOWN)
            }
            "jsx_opening_element" | "jsx_self_closing_element" => {
                if let Some(name) = field(node, "name") {
                    // Lowercase tags are built into the platform.
                    let builtin = name.kind() == "identifier"
                        && self.cx.text(name).starts_with(|c: char| c.is_lowercase());
                    if !builtin {
                        self.visit_as(name, RefKind::Call, NO_ARGS);
                    }
                }
                for attribute in fields(node, "attribute") {
                    self.visit_all(attribute);
                }
                UNKNOWN
            }
            "jsx_closing_element" | "jsx_text" | "jsx_namespace_name" | "property_identifier" => {
                UNKNOWN
            }
            "type_annotation" | "type_arguments" | "type_parameters" => {
                self.type_args(node);
                UNKNOWN
            }
            _ => {
                self.visit_all(node);
                UNKNOWN
            }
        }
    }

    // --- statements ---

    /// Declares the names of a block before its statements run.
    fn hoist(&mut self, block: Node<'t>) {
        if self.cx.at_top() {
            return;
        }
        for statement in children(block) {
            match statement.kind() {
                "function_declaration" | "generator_function_declaration" => {
                    if let Some(name) = field(statement, "name") {
                        let def = self.function_def(name, statement, statement);
                        self.hoisted.insert(statement.id(), def);
                    }
                }
                "lexical_declaration" | "variable_declaration" => {
                    for d in children(statement) {
                        let name = field(d, "name").filter(|n| n.kind() == "identifier");
                        let Some(name) = name else { continue };
                        match field(d, "value").filter(|v| is_function(*v)) {
                            Some(value) => {
                                let def = self.function_def(name, statement, value);
                                self.hoisted.insert(d.id(), def);
                            }
                            None => {
                                let sym = self.cx.node_sym(name);
                                self.cx.declare(sym, UNKNOWN);
                            }
                        }
                    }
                }
                "class_declaration" => {
                    if let Some(name) = field(statement, "name") {
                        let sym = self.cx.node_sym(name);
                        self.cx.declare(sym, UNKNOWN);
                    }
                }
                _ => {}
            }
        }
    }

    /// Defines a function called `name`, declared by `outer`.
    fn function_def(&mut self, name: Node<'t>, outer: Node<'t>, function: Node<'t>) -> u32 {
        if let Some(def) = self
            .hoisted
            .get(&outer.id())
            .or_else(|| name.parent().and_then(|p| self.hoisted.get(&p.id())))
        {
            return *def;
        }
        let def = self.cx.define(Kind::Function, name, outer);
        self.sign_function(def, outer, function);
        self.name_local(name, def);
        def
    }

    fn sign_function(&mut self, def: u32, outer: Node<'t>, function: Node<'t>) {
        let end = field(function, "body").map_or(function.end_byte(), |b| b.start_byte());
        self.cx.sign(def, outer, end);
        let signature = &mut self.cx.def_mut(def).signature;
        let kept = signature.trim_end_matches([' ', '=', '>', ';']).len();
        // `=>` before the body is noise, but a type may end in `>`.
        if signature.ends_with("=>") {
            signature.truncate(kept);
        }
    }

    fn name_local(&mut self, name: Node, def: u32) {
        if !self.cx.at_top() && self.cx.cur != self.namespace_def() {
            let sym = self.cx.node_sym(name);
            let ty = self.cx.ty(Ty::Def(def));
            self.cx.declare(sym, ty);
        }
    }

    /// The namespace whose body is being walked directly, if any.
    fn namespace_def(&self) -> Option<u32> {
        let def = self.cx.encl.checked_sub(1)?;
        (self.cx.defs.get(def as usize)?.kind == Kind::Module).then_some(def)
    }

    fn if_statement(&mut self, node: Node<'t>) {
        self.visit_field(node, "condition");
        let condition = field(node, "condition");
        let before = self.cx.snapshot();
        if let Some(c) = condition {
            self.narrow(c, true);
        }
        let consequence = field(node, "consequence");
        self.visit_field(node, "consequence");
        let after_yes = self.cx.snapshot();
        self.cx.restore(before);
        if let Some(c) = condition {
            self.narrow(c, false);
        }
        self.visit_field(node, "alternative");
        if !consequence.is_some_and(leaves) {
            self.cx.join(after_yes);
        }
    }

    fn narrow(&mut self, condition: Node<'t>, holds: bool) {
        match condition.kind() {
            "parenthesized_expression" => {
                if let Some(inner) = children(condition).first() {
                    self.narrow(*inner, holds);
                }
            }
            "unary_expression" if self.cx.text(condition).starts_with('!') => {
                if let Some(inner) = field(condition, "argument") {
                    self.narrow(inner, !holds);
                }
            }
            "binary_expression" => {
                let (left, right) = (field(condition, "left"), field(condition, "right"));
                let (Some(left), Some(right)) = (left, right) else {
                    return;
                };
                match field(condition, "operator").map_or("", |o| self.cx.text(o)) {
                    "&&" if holds => {
                        self.narrow(left, true);
                        self.narrow(right, true);
                    }
                    "||" if !holds => {
                        self.narrow(left, false);
                        self.narrow(right, false);
                    }
                    "instanceof" if holds => {
                        let refs = self.cx.refs.len();
                        let class = self.visit(right);
                        self.cx.refs.truncate(refs);
                        let ty = self.cx.wrap(class, Ty::Inst);
                        self.cx.narrow_to(left, ty);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    // --- modules ---

    fn add_import(&mut self, node: Node, module: Sym, what: What, alias: Sym, binds: bool) -> TyId {
        let index = self.cx.imports.len() as u32;
        let local = !self.cx.at_top();
        self.cx.imports.push(Import {
            module,
            level: 0,
            what,
            alias,
            encl: 0,
            local,
            reexport: !binds,
            binds,
            line: line_of(node),
        });
        let ty = self.cx.ty(Ty::Import(index));
        if let What::Item(name) = what {
            self.cx.refer(name, ty, RefKind::Import, node, NO_ARGS);
        }
        if local && binds {
            self.cx.declare(alias, ty);
        }
        ty
    }

    fn module_name(&mut self, source: Node) -> Sym {
        let text = literal(self.cx.text(source)).unwrap_or("").to_string();
        self.cx.sym(&text)
    }

    fn import(&mut self, node: Node<'t>) {
        let Some(source) = field(node, "source") else {
            // `import x = require("y")`
            if let Some(clause) = child_of(node, "import_require_clause") {
                let name = child_of(clause, "identifier");
                let source = field(clause, "source");
                if let (Some(name), Some(source)) = (name, source) {
                    let module = self.module_name(source);
                    let alias = self.cx.node_sym(name);
                    self.add_import(name, module, What::Module, alias, true);
                }
            }
            return;
        };
        let module = self.module_name(source);
        let Some(clause) = child_of(node, "import_clause") else {
            return;
        };
        for part in children(clause) {
            match part.kind() {
                "identifier" => {
                    let default = self.cx.sym("default");
                    let alias = self.cx.node_sym(part);
                    self.add_import(part, module, What::Item(default), alias, true);
                }
                "namespace_import" => {
                    if let Some(name) = children(part).first() {
                        let alias = self.cx.node_sym(*name);
                        self.add_import(*name, module, What::Module, alias, true);
                    }
                }
                "named_imports" => {
                    for item in children(part) {
                        if let Some((name, alias)) = self.specifier(item) {
                            self.add_import(item, module, What::Item(name), alias, true);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn specifier(&mut self, item: Node) -> Option<(Sym, Sym)> {
        let name = field(item, "name")?;
        let text = literal(self.cx.text(name)).unwrap_or(self.cx.text(name));
        let name = self.cx.sym(text);
        let alias = field(item, "alias").map_or(name, |a| self.cx.node_sym(a));
        Some((name, alias))
    }

    fn export(&mut self, node: Node<'t>) {
        for decorator in fields(node, "decorator") {
            self.visit(decorator);
        }
        let is_default = child_of(node, "default").is_some();
        if let Some(source) = field(node, "source") {
            let module = self.module_name(source);
            if let Some(clause) = child_of(node, "export_clause") {
                for item in children(clause) {
                    if let Some((name, alias)) = self.specifier(item) {
                        self.add_import(item, module, What::Item(name), alias, false);
                    }
                }
            } else if let Some(ns) = child_of(node, "namespace_export") {
                if let Some(name) = children(ns).first() {
                    let alias = self.cx.node_sym(*name);
                    self.add_import(*name, module, What::Module, alias, false);
                }
            } else {
                let star = self.cx.sym("*");
                self.add_import(node, module, What::All, star, false);
            }
            return;
        }
        if let Some(declaration) = field(node, "declaration") {
            let first = self.cx.defs.len();
            self.visit(declaration);
            let cur = self.cx.cur;
            for def in &mut self.cx.defs[first..] {
                if def.parent == cur {
                    def.flags |= flag::EXPORTED;
                    if is_default {
                        def.flags |= flag::DEFAULT;
                    }
                }
            }
            return;
        }
        if let Some(clause) = child_of(node, "export_clause") {
            for item in children(clause) {
                if let (Some((_, alias)), Some(name)) = (self.specifier(item), field(item, "name"))
                {
                    let ty = self.cx.use_name(name, RefKind::Import, NO_ARGS);
                    self.cx.exports.push((alias, ty));
                }
            }
            return;
        }
        let key = if is_default { "default" } else { "export=" };
        let value = field(node, "value").or_else(|| children(node).last().copied());
        if let Some(value) = value {
            let ty = self.visit(value);
            let key = self.cx.sym(key);
            self.cx.exports.push((key, ty));
        }
    }

    fn namespace(&mut self, node: Node<'t>) {
        let (Some(name), Some(body)) = (field(node, "name"), field(node, "body")) else {
            return;
        };
        if name.kind() == "string" || !matches!(name.kind(), "identifier" | "nested_identifier") {
            return self.visit_all(body);
        }
        let def = self.cx.define(Kind::Module, name, node);
        self.cx.sign(def, node, body.start_byte());
        let (cur, encl) = (self.cx.cur, self.cx.encl);
        (self.cx.cur, self.cx.encl) = (Some(def), def + 1);
        self.visit_all(body);
        (self.cx.cur, self.cx.encl) = (cur, encl);
    }

    // --- declarations ---

    fn declarator(&mut self, node: Node<'t>) {
        let Some(name) = field(node, "name") else {
            return;
        };
        let value = field(node, "value");
        let annotation = field(node, "type").map(|t| self.type_of(t));
        let outer = node.parent().unwrap_or(node);
        let inner = value.map(unwrapped);
        if name.kind() == "identifier"
            && let Some(function) = inner.filter(|v| is_function(*v))
        {
            let def = self.function_def(name, outer, function);
            self.function(function, Some(def), &[], annotation.unwrap_or(UNKNOWN));
            return;
        }
        if name.kind() == "identifier"
            && let Some(class) = inner.filter(|v| v.kind() == "class")
        {
            self.class(class, Some((name, outer)));
            return;
        }
        if let Some(module) = value.and_then(|v| self.required(v)) {
            match name.kind() {
                "identifier" => {
                    let alias = self.cx.node_sym(name);
                    self.add_import(name, module, What::Module, alias, true);
                }
                "object_pattern" => {
                    for part in children(name) {
                        let (key, target) = match part.kind() {
                            "pair_pattern" => (field(part, "key"), field(part, "value")),
                            _ => (Some(part), Some(part)),
                        };
                        if let (Some(key), Some(target)) = (key, target) {
                            let item = self.cx.node_sym(key);
                            let alias = self.cx.node_sym(target);
                            self.add_import(key, module, What::Item(item), alias, true);
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        // Members of an object literal belong to the variable that holds it.
        let object = value.and_then(object_in);
        if name.kind() == "identifier" && (self.at_module_level() || object.is_some()) {
            let kind = match child_of(outer, "const") {
                Some(_) => Kind::Const,
                None => Kind::Var,
            };
            let def = self.cx.define(kind, name, outer);
            self.cx.sign(def, outer, node.end_byte());
            self.name_local(name, def);
            if object.is_some() {
                self.anonymous = Some(def);
            }
            let wanted = annotation.unwrap_or(UNKNOWN);
            let ty = value.map_or(UNKNOWN, |v| self.visit_for(v, wanted));
            self.anonymous = None;
            self.cx.def_mut(def).ty = match annotation {
                // Keep the members that are written out.
                Some(declared) if object.is_some() => self.cx.union([declared, ty]),
                Some(declared) => declared,
                None => ty,
            };
            return;
        }
        let wanted = annotation.unwrap_or(UNKNOWN);
        let ty = value.map_or(UNKNOWN, |v| self.visit_for(v, wanted));
        self.bind(name, annotation.unwrap_or(ty));
    }

    fn at_module_level(&self) -> bool {
        self.cx.at_top() || (self.cx.cur.is_some() && self.cx.cur == self.namespace_def())
    }

    /// Module name in `require("x")`.
    fn required(&mut self, node: Node<'t>) -> Option<Sym> {
        let function = field(node, "function")?;
        if node.kind() != "call_expression" || self.cx.text(function) != "require" {
            return None;
        }
        let args = children(field(node, "arguments")?);
        let [source] = args.as_slice() else {
            return None;
        };
        (source.kind() == "string").then(|| self.module_name(*source))
    }

    /// Gives the names in a pattern their share of `ty`.
    fn bind(&mut self, target: Node<'t>, ty: TyId) {
        match target.kind() {
            "identifier" => {
                if self.at_module_level() {
                    let outer = target.parent().unwrap_or(target);
                    let def = self.cx.define(Kind::Var, target, outer);
                    self.cx.sign(def, target, target.end_byte());
                    self.cx.def_mut(def).ty = ty;
                } else {
                    let sym = self.cx.node_sym(target);
                    self.cx.declare(sym, ty);
                }
            }
            "object_pattern" => {
                for part in children(target) {
                    match part.kind() {
                        "shorthand_property_identifier_pattern" => self.bind_member(part, part, ty),
                        "object_assignment_pattern" => {
                            self.visit_field(part, "right");
                            if let Some(name) = field(part, "left") {
                                self.bind_member(name, name, ty);
                            }
                        }
                        "pair_pattern" => {
                            if let (Some(key), Some(value)) =
                                (field(part, "key"), field(part, "value"))
                            {
                                self.bind_member(key, value, ty);
                            }
                        }
                        "rest_pattern" => {
                            if let Some(name) = children(part).first() {
                                self.bind(*name, ty);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "array_pattern" => {
                for (i, part) in children(target).into_iter().enumerate() {
                    let item = self.cx.wrap(ty, |t| Ty::Nth(t, i.min(255) as u8));
                    self.bind(part, item);
                }
            }
            "assignment_pattern" => {
                let default = self.visit_field(target, "right");
                let ty = if ty == UNKNOWN && default != EXTERNAL {
                    default
                } else {
                    ty
                };
                if let Some(left) = field(target, "left") {
                    self.bind(left, ty);
                }
            }
            "rest_pattern" => {
                if let Some(name) = children(target).first() {
                    self.bind(*name, ty);
                }
            }
            _ => {
                self.visit(target);
            }
        }
    }

    fn bind_member(&mut self, key: Node<'t>, target: Node<'t>, object: TyId) {
        let ty = if key.kind() == "computed_property_name" {
            self.visit_all(key);
            UNKNOWN
        } else {
            self.cx.use_attr(object, key, RefKind::Value, NO_ARGS)
        };
        if target.kind() == "shorthand_property_identifier_pattern" {
            if self.at_module_level() {
                let def = self.cx.define(Kind::Var, target, target);
                self.cx.sign(def, target, target.end_byte());
                self.cx.def_mut(def).ty = ty;
            } else {
                let sym = self.cx.node_sym(target);
                self.cx.declare(sym, ty);
            }
        } else {
            self.bind(target, ty);
        }
    }

    /// Walks a function's parameters and body, and gives its type.
    fn function(
        &mut self,
        node: Node<'t>,
        def: Option<u32>,
        hints: &[TyId],
        declared: TyId,
    ) -> TyId {
        let types = self.type_params.len();
        let outer_this = self.this;
        let outer_cur = self.cx.cur;
        if let Some(def) = def {
            self.cx.cur = Some(def);
        }
        let keeps_this = node.kind() == "arrow_function"
            || node.kind().contains("method")
            || node.kind().contains("signature");
        let bound = self.bound_this.take();
        if !keeps_this {
            self.this = bound.unwrap_or(UNKNOWN);
        }
        self.cx.enter_function();
        let own_types = self.type_parameters(node);
        let hints: Vec<TyId> = if hints.is_empty() && declared != UNKNOWN {
            // `const f: Handler = (c) => ...` takes its types from Handler.
            (0..4)
                .map(|param| {
                    self.cx.ty(Ty::ArgOf {
                        callee: declared,
                        arg: u8::MAX,
                        param,
                    })
                })
                .collect()
        } else {
            hints.to_vec()
        };
        let mut params = Vec::new();
        let mut variadic = false;
        if let Some(only) = field(node, "parameter") {
            let ty = hints.first().copied().unwrap_or(UNKNOWN);
            self.bind(only, ty);
            params.push(ty);
        }
        let list = field(node, "parameters").map(children).unwrap_or_default();
        let mut position = 0;
        for param in list {
            let pattern = field(param, "pattern").unwrap_or(param);
            if pattern.kind() == "this" {
                if let Some(ty) = field(param, "type") {
                    self.this = self.type_of(ty);
                }
                continue;
            }
            for decorator in fields(param, "decorator") {
                self.visit(decorator);
            }
            let annotation = field(param, "type").map(|t| self.type_of(t));
            let default = field(param, "value").map(|v| self.visit(v));
            let ty = annotation
                .or(hints.get(position).copied())
                .or(default.filter(|d| *d != EXTERNAL))
                .unwrap_or(UNKNOWN);
            variadic = pattern.kind() == "rest_pattern";
            self.bind(pattern, ty);
            params.push(ty);
            position += 1;
            if let Some(class) = self.class
                && (child_of(param, "accessibility_modifier").is_some()
                    || child_of(param, "readonly").is_some())
                && pattern.kind() == "identifier"
            {
                let field = self.cx.define(Kind::Field, pattern, param);
                self.cx.sign(field, param, param.end_byte());
                let d = self.cx.def_mut(field);
                d.parent = Some(class);
                d.ty = ty;
            }
        }
        let annotated = field(node, "return_type").map(|t| self.type_of(t));
        let mut result = NOTHING;
        let is_async = child_of(node, "async").is_some();
        let returns = match annotated {
            Some(ty) if is_async => self.cx.wrap(ty, Ty::Unwrap),
            other => other.unwrap_or(UNKNOWN),
        };
        let outer_returns = std::mem::replace(&mut self.returns, returns);
        if let Some(body) = field(node, "body") {
            if body.kind() == "statement_block" {
                self.hoist(body);
                self.visit_all(body);
            } else {
                result = self.visit_for(body, returns);
            }
        }
        self.returns = outer_returns;
        let frame = self.cx.leave_function();
        let returned = if frame.yields.is_empty() {
            self.cx.union(frame.returns.into_iter().chain([result]))
        } else {
            let item = self.cx.union(frame.yields);
            self.cx.seq(item)
        };
        let ret = annotated.unwrap_or(returned);
        self.cx.cur = outer_cur;
        self.this = outer_this;
        self.type_params.truncate(types);
        if let Some(def) = def {
            let d = self.cx.def_mut(def);
            d.ty = ret;
            d.params = params.clone();
            d.type_params = own_types;
            if variadic {
                d.flags |= flag::VARIADIC;
            }
        }
        self.cx.ty(Ty::Fn(params.into(), ret))
    }

    /// Brings type parameters into scope and gives them in order.
    fn type_parameters(&mut self, node: Node<'t>) -> Vec<TyId> {
        let mut out = Vec::new();
        for param in field(node, "type_parameters")
            .map(children)
            .unwrap_or_default()
        {
            let Some(name) = field(param, "name") else {
                continue;
            };
            let sym = self.cx.node_sym(name);
            // In scope for its own constraint.
            self.type_params.push((sym, UNKNOWN));
            let slot = self.type_params.len() - 1;
            let constraint = field(param, "constraint").map(|c| self.type_args(c));
            if let Some(default) = field(param, "value") {
                self.type_args(default);
            }
            let constraint = constraint.and_then(|c| c.first().copied());
            let constraint = constraint.filter(|c| *c != EXTERNAL).unwrap_or(UNKNOWN);
            let ty = self.cx.ty(Ty::Param(sym, constraint));
            self.type_params[slot].1 = ty;
            out.push(ty);
        }
        out
    }

    fn class(&mut self, node: Node<'t>, named: Option<(Node<'t>, Node<'t>)>) -> TyId {
        for decorator in fields(node, "decorator") {
            self.visit(decorator);
        }
        let types = self.type_params.len();
        let Some((name, outer)) = named.or_else(|| field(node, "name").map(|n| (n, node))) else {
            // A class with no name cannot be referred to; still walk it.
            if let Some(body) = field(node, "body") {
                for member in children(body) {
                    self.visit_field(member, "value");
                    if member.kind() == "method_definition" {
                        self.function(member, None, &[], UNKNOWN);
                    }
                }
            }
            return UNKNOWN;
        };
        let def = self.cx.define(Kind::Class, name, outer);
        self.name_local(name, def);
        self.cx.def_mut(def).type_params = self.type_parameters(node);
        let mut bases = Vec::new();
        for heritage in children(node) {
            if heritage.kind() != "class_heritage" {
                continue;
            }
            for clause in children(heritage) {
                match clause.kind() {
                    "extends_clause" => {
                        for value in fields(clause, "value") {
                            bases.push(self.visit_as(value, RefKind::Inherit, NO_ARGS));
                        }
                        for args in fields(clause, "type_arguments") {
                            self.type_args(args);
                        }
                    }
                    "implements_clause" => {
                        for ty in children(clause) {
                            bases.push(self.supertype(ty));
                        }
                    }
                    _ => bases.push(self.visit_as(clause, RefKind::Inherit, NO_ARGS)),
                }
            }
        }
        let body = field(node, "body");
        let end = body.map_or(node.end_byte(), |b| b.start_byte());
        self.cx.sign(def, outer, end);
        self.cx.def_mut(def).bases = bases;
        let outer_class = self.class.replace(def);
        let outer_this = self.this;
        let (cur, encl) = (self.cx.cur, self.cx.encl);
        self.cx.cur = Some(def);
        if let Some(body) = body {
            self.members(body, def);
        }
        (self.cx.cur, self.cx.encl) = (cur, encl);
        self.this = outer_this;
        self.class = outer_class;
        self.type_params.truncate(types);
        self.cx.ty(Ty::SelfClass(def))
    }

    /// A type in an `implements` or interface `extends` list.
    fn supertype(&mut self, node: Node<'t>) -> TyId {
        let first = self.cx.refs.len();
        let ty = self.type_of(node);
        if let Some(r) = self.cx.refs.get_mut(first) {
            r.kind = RefKind::Inherit;
        }
        ty
    }

    /// Defines every member first, so bodies can refer to all of them.
    fn members(&mut self, body: Node<'t>, class: u32) {
        let instance = self.cx.ty(Ty::SelfInst(class));
        let constructor = self.cx.ty(Ty::SelfClass(class));
        let mut later = Vec::new();
        for member in children(body) {
            match member.kind() {
                "method_definition"
                | "method_signature"
                | "abstract_method_signature"
                | "call_signature"
                | "construct_signature" => {
                    let def = match field(member, "name") {
                        Some(name) => {
                            let Some(sym) = self.key(name) else {
                                later.push((member, None));
                                continue;
                            };
                            self.cx.define_as(Kind::Method, sym, name, member)
                        }
                        None => {
                            let sym = match member.kind() {
                                "call_signature" => self.cx.sym("()"),
                                _ => self.cx.sym("new()"),
                            };
                            self.cx.define_as(Kind::Method, sym, member, member)
                        }
                    };
                    self.sign_function(def, member, member);
                    if child_of(member, "get").is_some() || child_of(member, "set").is_some() {
                        self.cx.flag(def, flag::PROPERTY);
                    }
                    if child_of(member, "static").is_some() {
                        self.cx.flag(def, flag::STATIC);
                    }
                    if field(member, "body").is_none() {
                        self.cx.flag(def, flag::DECL);
                    }
                    later.push((member, Some(def)));
                }
                "public_field_definition" | "field_definition" | "property_signature" => {
                    let name = field(member, "name").or_else(|| field(member, "property"));
                    let Some((name, sym)) = name.and_then(|n| Some((n, self.key(n)?))) else {
                        later.push((member, None));
                        continue;
                    };
                    let function = field(member, "value")
                        .map(unwrapped)
                        .filter(|v| is_function(*v));
                    let kind = if function.is_some() {
                        Kind::Method
                    } else {
                        Kind::Field
                    };
                    let def = self.cx.define_as(kind, sym, name, member);
                    match function {
                        Some(function) => self.sign_function(def, member, function),
                        None => {
                            let end = field(member, "type").or(field(member, "value"));
                            let end = end.map_or(member.end_byte(), |n| n.end_byte());
                            self.cx.sign(def, member, end);
                        }
                    }
                    if child_of(member, "static").is_some() {
                        self.cx.flag(def, flag::STATIC);
                    }
                    later.push((member, Some(def)));
                }
                _ => later.push((member, None)),
            }
        }
        for (member, def) in later {
            for decorator in fields(member, "decorator") {
                self.visit(decorator);
            }
            let is_static = child_of(member, "static").is_some();
            self.this = if is_static { constructor } else { instance };
            let Some(def) = def else {
                match member.kind() {
                    "class_static_block" => {
                        self.this = constructor;
                        self.visit_all(member);
                    }
                    "method_definition" => {
                        self.function(member, None, &[], UNKNOWN);
                    }
                    "index_signature" | "decorator" => {
                        self.visit_all(member);
                    }
                    _ => {
                        self.visit_field(member, "value");
                    }
                }
                continue;
            };
            let annotation = field(member, "type").map(|t| {
                self.anonymous = Some(def);
                let ty = self.type_of(t);
                self.anonymous = None;
                ty
            });
            match field(member, "value") {
                Some(value) if is_function(unwrapped(value)) => {
                    let declared = annotation.unwrap_or(UNKNOWN);
                    self.function(unwrapped(value), Some(def), &[], declared);
                }
                Some(value) => {
                    let outer = self.cx.cur.replace(def);
                    let ty = self.visit(value);
                    self.cx.cur = outer;
                    self.cx.def_mut(def).ty = annotation.unwrap_or(ty);
                }
                None if self.cx.defs[def as usize].kind == Kind::Method => {
                    self.function(member, Some(def), &[], UNKNOWN);
                }
                None => self.cx.def_mut(def).ty = annotation.unwrap_or(UNKNOWN),
            }
        }
    }

    /// Name of a property, unless it is computed.
    fn key(&mut self, node: Node<'t>) -> Option<Sym> {
        match node.kind() {
            "property_identifier" | "private_property_identifier" | "identifier" | "number" => {
                Some(self.cx.node_sym(node))
            }
            "string" => {
                let text = literal(self.cx.text(node))?.to_string();
                Some(self.cx.sym(&text))
            }
            _ => None,
        }
    }

    fn interface(&mut self, node: Node<'t>) {
        let Some(name) = field(node, "name") else {
            return;
        };
        let types = self.type_params.len();
        let def = self.cx.define(Kind::Interface, name, node);
        self.name_local(name, def);
        self.cx.def_mut(def).type_params = self.type_parameters(node);
        let mut bases = Vec::new();
        if let Some(clause) = child_of(node, "extends_type_clause") {
            for ty in children(clause) {
                bases.push(self.supertype(ty));
            }
        }
        let body = field(node, "body");
        self.cx
            .sign(def, node, body.map_or(node.end_byte(), |b| b.start_byte()));
        self.cx.def_mut(def).bases = bases;
        if let Some(body) = body {
            self.type_members(body, def);
        }
        self.type_params.truncate(types);
    }

    fn type_members(&mut self, body: Node<'t>, def: u32) {
        let (this, cur) = (self.this, self.cx.cur);
        self.cx.cur = Some(def);
        self.members(body, def);
        self.this = this;
        self.cx.cur = cur;
    }

    fn alias(&mut self, node: Node<'t>) {
        let (Some(name), Some(value)) = (field(node, "name"), field(node, "value")) else {
            return;
        };
        let types = self.type_params.len();
        let def = self.cx.define(Kind::Type, name, node);
        self.cx.sign(def, node, node.end_byte());
        self.name_local(name, def);
        self.type_parameters(node);
        self.anonymous = Some(def);
        let cur = self.cx.cur.replace(def);
        let ty = self.type_of(value);
        self.cx.cur = cur;
        self.anonymous = None;
        self.cx.def_mut(def).ty = ty;
        self.type_params.truncate(types);
    }

    fn enumeration(&mut self, node: Node<'t>) {
        let (Some(name), Some(body)) = (field(node, "name"), field(node, "body")) else {
            return;
        };
        let def = self.cx.define(Kind::Enum, name, node);
        self.cx.sign(def, node, body.start_byte());
        self.name_local(name, def);
        let cur = self.cx.cur.replace(def);
        let ty = self.cx.ty(Ty::SelfInst(def));
        for member in children(body) {
            let name = field(member, "name").unwrap_or(member);
            if let Some(sym) = self.key(name) {
                let item = self.cx.define_as(Kind::Member, sym, name, member);
                self.cx.sign(item, member, member.end_byte());
                self.cx.def_mut(item).ty = ty;
            }
            self.visit_field(member, "value");
        }
        self.cx.cur = cur;
    }

    // --- expressions ---

    fn object(&mut self, node: Node<'t>) -> TyId {
        let wanted = std::mem::replace(&mut self.expected, UNKNOWN);
        let mut owner = self.anonymous.take();
        let items = children(node);
        let has_methods = items.iter().any(|item| {
            item.kind() == "method_definition"
                || field(*item, "value").is_some_and(|v| is_function(unwrapped(v)))
        });
        if owner.is_none() && has_methods {
            // Its methods need something to belong to.
            let unnamed = self.cx.sym("");
            owner = Some(self.cx.define_as(Kind::Var, unnamed, node, node));
        }
        let outer_cur = self.cx.cur;
        let outer_this = self.this;
        if let Some(def) = owner {
            self.cx.cur = Some(def);
            if !matches!(wanted, UNKNOWN | EXTERNAL) {
                self.cx.def_mut(def).bases.push(wanted);
            }
        }
        let own = owner.map(|def| self.cx.ty(Ty::SelfInst(def)));
        let mut spread = Vec::new();
        for item in items {
            let key = field(item, "key").or(field(item, "name"));
            let key = key.or((item.kind() == "shorthand_property_identifier").then_some(item));
            if let Some(key) = key.filter(|_| wanted != UNKNOWN)
                && let Some(sym) = self.key(key)
            {
                // Writing a member of a known type is a use of it.
                let member = self.cx.wrap(wanted, |w| Ty::Part(w, sym));
                if member != EXTERNAL {
                    self.cx.refer(sym, member, RefKind::Value, key, NO_ARGS);
                }
            }
            match item.kind() {
                "pair" => {
                    let (Some(key), Some(value)) = (field(item, "key"), field(item, "value"))
                    else {
                        continue;
                    };
                    if key.kind() == "computed_property_name" {
                        self.visit_all(key);
                    }
                    let sym = self.key(key);
                    let inner = match sym {
                        Some(sym) => self.cx.wrap(wanted, |w| Ty::Attr(w, sym)),
                        None => UNKNOWN,
                    };
                    let (Some(sym), Some(_)) = (sym, owner) else {
                        self.visit_for(value, inner);
                        continue;
                    };
                    let function = Some(unwrapped(value)).filter(|v| is_function(*v));
                    let kind = match function {
                        Some(_) => Kind::Method,
                        None => Kind::Field,
                    };
                    let def = self.cx.define_as(kind, sym, key, item);
                    if let Some(function) = function {
                        self.sign_function(def, item, function);
                        self.bound_this = own;
                        self.function(function, Some(def), &[], UNKNOWN);
                    } else {
                        self.cx.sign(def, item, item.end_byte());
                        if object_in(value).is_some() {
                            self.anonymous = Some(def);
                        }
                        let ty = self.visit_for(value, inner);
                        self.anonymous = None;
                        self.cx.def_mut(def).ty = ty;
                    }
                }
                "method_definition" => {
                    let sym = field(item, "name").and_then(|n| Some((n, self.key(n)?)));
                    let def = match (owner, sym) {
                        (Some(_), Some((name, sym))) => {
                            let def = self.cx.define_as(Kind::Method, sym, name, item);
                            self.sign_function(def, item, item);
                            if child_of(item, "get").is_some() {
                                self.cx.flag(def, flag::PROPERTY);
                            }
                            Some(def)
                        }
                        _ => None,
                    };
                    self.this = own.unwrap_or(UNKNOWN);
                    self.function(item, def, &[], UNKNOWN);
                    self.this = outer_this;
                }
                "shorthand_property_identifier" => {
                    let ty = self.cx.use_name(item, RefKind::Value, NO_ARGS);
                    if owner.is_some() {
                        let def = self.cx.define(Kind::Field, item, item);
                        self.cx.sign(def, item, item.end_byte());
                        self.cx.def_mut(def).ty = ty;
                    }
                }
                "spread_element" => {
                    if let Some(value) = children(item).first() {
                        spread.push(self.visit(*value));
                    }
                }
                _ => {
                    self.visit(item);
                }
            }
        }
        self.cx.cur = outer_cur;
        match own {
            Some(own) => self.cx.union(spread.into_iter().chain([own])),
            None if spread.is_empty() => UNKNOWN,
            None => self.cx.union(spread.into_iter().chain([UNKNOWN])),
        }
    }

    fn assignment(&mut self, node: Node<'t>) -> TyId {
        let (Some(left), Some(right)) = (field(node, "left"), field(node, "right")) else {
            return UNKNOWN;
        };
        match left.kind() {
            "identifier" => {
                let ty = self.visit(right);
                let sym = self.cx.node_sym(left);
                match self.cx.local(sym).map(|t| self.cx.ty_of(t).clone()) {
                    Some(Ty::Def(_)) | None => {
                        self.cx.use_name(left, RefKind::Value, NO_ARGS);
                    }
                    Some(_) => self.cx.assign(sym, ty),
                }
                ty
            }
            "member_expression" => self.assign_member(node, left, right),
            _ => {
                let ty = self.visit(right);
                self.visit(left);
                ty
            }
        }
    }

    /// `module.exports = { ... }`: each member is an export of the file.
    fn exported_object(&mut self, object: Node<'t>) {
        for item in children(object) {
            let key = field(item, "key").or(field(item, "name")).unwrap_or(item);
            let value = field(item, "value").map(unwrapped);
            let function = match item.kind() {
                "method_definition" => Some(item),
                _ => value.filter(|v| is_function(*v)),
            };
            let shorthand = item.kind() == "shorthand_property_identifier";
            let Some(sym) = self
                .key(key)
                .or_else(|| shorthand.then(|| self.cx.node_sym(item)))
            else {
                self.visit(item);
                continue;
            };
            if let Some(function) = function {
                let def = self.cx.define_as(Kind::Function, sym, key, item);
                self.sign_function(def, item, function);
                self.cx.flag(def, flag::EXPORTED);
                self.function(function, Some(def), &[], UNKNOWN);
                continue;
            }
            let ty = match (item.kind(), value) {
                ("shorthand_property_identifier", _) => self.visit(item),
                ("pair", Some(value)) => {
                    let ty = self.visit(value);
                    if !matches!(
                        self.cx.ty_of(ty),
                        Ty::Name(..) | Ty::Import(_) | Ty::Attr(..)
                    ) {
                        let def = self.cx.define_as(Kind::Var, sym, key, item);
                        self.cx.sign(def, item, item.end_byte());
                        self.cx.def_mut(def).ty = ty;
                        self.cx.flag(def, flag::EXPORTED);
                        continue;
                    }
                    ty
                }
                _ => {
                    self.visit(item);
                    continue;
                }
            };
            self.cx.exports.push((sym, ty));
        }
    }

    fn assign_member(&mut self, node: Node<'t>, left: Node<'t>, right: Node<'t>) -> TyId {
        let (Some(object), Some(name)) = (field(left, "object"), field(left, "property")) else {
            return self.visit(right);
        };
        self.cx.widen(left);
        let target = self.cx.text(left);
        let object_text = self.cx.text(object);
        let function = Some(unwrapped(right)).filter(|v| is_function(*v));
        if target == "module.exports" && self.cx.at_top() {
            if right.kind() == "object" {
                self.exported_object(right);
                return UNKNOWN;
            }
            let ty = self.visit(right);
            let key = self.cx.sym("export=");
            self.cx.exports.push((key, ty));
            return ty;
        }
        let is_export = matches!(object_text, "exports" | "module.exports");
        if is_export && self.cx.at_top() {
            let sym = self.cx.node_sym(name);
            if let Some(function) = function {
                let def = self.cx.define(Kind::Function, name, node);
                self.sign_function(def, node, function);
                self.cx.flag(def, flag::EXPORTED);
                self.function(function, Some(def), &[], UNKNOWN);
                return self.cx.ty(Ty::Def(def));
            }
            let ty = self.visit(right);
            if !matches!(
                self.cx.ty_of(ty),
                Ty::Name(..) | Ty::Import(_) | Ty::Attr(..)
            ) {
                let def = self.cx.define(Kind::Var, name, node);
                self.cx.sign(def, node, node.end_byte());
                self.cx.def_mut(def).ty = ty;
                self.cx.flag(def, flag::EXPORTED);
            } else {
                self.cx.exports.push((sym, ty));
            }
            return ty;
        }
        // `Foo.prototype.bar = ...` defines a member of Foo.
        let holder = match field(object, "property").map(|p| self.cx.text(p)) {
            Some("prototype") => field(object, "object").unwrap_or(object),
            _ => object,
        };
        let holder_ty = self.visit(holder);
        let sym = self.cx.node_sym(name);
        let owner = match *self.cx.ty_of(holder_ty) {
            Ty::SelfInst(class) if self.class == Some(class) => {
                let exists = self.cx.existing_member(class, sym).is_some();
                (!exists).then_some((Some(class), None))
            }
            Ty::Name(..) if self.cx.at_top() => {
                let new = !self.assigned.contains_key(&(holder_ty, sym));
                new.then_some((None, Some(holder_ty)))
            }
            _ => None,
        };
        let Some((parent, owner)) = owner else {
            let ty = self.visit(right);
            self.cx.use_attr(holder_ty, name, RefKind::Value, NO_ARGS);
            return ty;
        };
        let kind = match function {
            Some(_) => Kind::Method,
            None => Kind::Field,
        };
        let def = self.cx.define(kind, name, node);
        self.cx.def_mut(def).parent = parent;
        self.cx.def_mut(def).owner = owner;
        self.assigned.insert((holder_ty, sym), def);
        let ty = if let Some(function) = function {
            self.sign_function(def, node, function);
            self.bound_this = Some(self.cx.wrap(holder_ty, Ty::Inst));
            let class = self.class.take();
            let ty = self.function(function, Some(def), &[], UNKNOWN);
            self.class = class;
            return ty;
        } else {
            self.cx.sign(def, node, node.end_byte());
            self.visit(right)
        };
        self.cx.def_mut(def).ty = ty;
        ty
    }

    fn call(&mut self, node: Node<'t>) -> TyId {
        let Some(function) = field(node, "function") else {
            return UNKNOWN;
        };
        if let Some(module) = self.required(node) {
            let none = self.cx.sym("");
            return self.add_import(node, module, What::Module, none, false);
        }
        let arguments = field(node, "arguments");
        if function.kind() == "import" {
            let source = arguments.and_then(|a| children(a).first().copied());
            if let Some(source) = source.filter(|s| s.kind() == "string") {
                let module = self.module_name(source);
                let none = self.cx.sym("");
                let ty = self.add_import(node, module, What::Module, none, false);
                return self.cx.seq(ty);
            }
        }
        let count = arguments.map_or(0, |a| children(a).len()).min(254) as u8;
        let callee = self.visit_as(function, RefKind::Call, count);
        let target = match field(node, "type_arguments") {
            Some(types) => {
                let types = self.type_args(types);
                self.cx.wrap(callee, |c| Ty::Applied(c, types.into()))
            }
            None => callee,
        };
        let Some(arguments) = arguments else {
            return self.cx.call(target, &[]);
        };
        if arguments.kind() != "arguments" {
            self.visit(arguments);
            return self.cx.call(target, &[]);
        }
        let titled = self.test_title(function, arguments);
        let outer = self.cx.cur;
        if let Some(def) = titled {
            self.cx.cur = Some(def);
        }
        let args = self.arguments(arguments, callee);
        self.cx.cur = outer;
        endpoints::js_call(self.cx, node, callee, &children(arguments));
        self.cx.call_with(target, &args)
    }

    /// Walks the arguments of a call and gives their values.
    fn arguments(&mut self, arguments: Node<'t>, callee: TyId) -> Vec<TyId> {
        let mut values = Vec::new();
        for (i, arg) in children(arguments).into_iter().enumerate() {
            if is_function(arg) {
                let hints: Vec<TyId> = (0..4)
                    .map(|param| {
                        self.cx.wrap(callee, |callee| Ty::ArgOf {
                            callee,
                            arg: i.min(254) as u8,
                            param,
                        })
                    })
                    .collect();
                values.push(self.function(arg, None, &hints, UNKNOWN));
            } else {
                let wanted = match arg.kind() {
                    "object" | "array" => self.cx.wrap(callee, |callee| Ty::ArgOf {
                        callee,
                        arg: i.min(254) as u8,
                        param: u8::MAX,
                    }),
                    _ => UNKNOWN,
                };
                values.push(self.visit_for(arg, wanted));
            }
        }
        values
    }

    /// `it("does x", () => ...)` in a test file is a test called "does x".
    fn test_title(&mut self, function: Node<'t>, arguments: Node<'t>) -> Option<u32> {
        if !self.cx.test_file {
            return None;
        }
        let head = self.cx.text(function).split(['.', '(']).next()?;
        if !matches!(head, "describe" | "it" | "test" | "suite" | "bench") {
            return None;
        }
        let args = children(arguments);
        let title = args.first()?;
        if !matches!(title.kind(), "string" | "template_string")
            || !args.iter().any(|a| is_function(*a))
        {
            return None;
        }
        let text = shorten(&redact(literal(self.cx.text(*title))?), 60);
        let sym = self.cx.sym(&text);
        let node = arguments.parent()?;
        let def = self.cx.define_as(Kind::Test, sym, *title, node);
        Some(def)
    }

    // --- types ---

    fn type_args(&mut self, node: Node<'t>) -> Vec<TyId> {
        children(node).iter().map(|c| self.type_of(*c)).collect()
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
        let owner = match node.kind() {
            "object_type" | "intersection_type" | "union_type" | "parenthesized_type"
            | "type_annotation" => self.anonymous,
            _ => self.anonymous.take(),
        };
        match node.kind() {
            "type_annotation"
            | "parenthesized_type"
            | "readonly_type"
            | "optional_type"
            | "rest_type"
            | "constraint"
            | "default_type"
            | "asserts"
            | "asserts_annotation"
            | "type_predicate_annotation"
            | "opting_type_annotation"
            | "omitting_type_annotation" => {
                self.type_args(node).first().copied().unwrap_or(UNKNOWN)
            }
            "type_identifier" | "identifier" => self.type_name(node),
            "nested_type_identifier" => {
                let module = self.visit_field(node, "module");
                let Some(name) = field(node, "name") else {
                    return UNKNOWN;
                };
                let class = self.cx.use_attr(module, name, RefKind::Type, NO_ARGS);
                self.cx.wrap(class, Ty::Inst)
            }
            "generic_type" => {
                let Some(name) = field(node, "name") else {
                    return UNKNOWN;
                };
                let base = self.type_of(name);
                let args = field(node, "type_arguments")
                    .map(|t| self.type_args(t))
                    .unwrap_or_default();
                let first = args.first().copied().unwrap_or(UNKNOWN);
                match self.cx.text(name) {
                    n if SEQUENCES.contains(&n) => self.cx.seq(first),
                    n if SAME.contains(&n) => first,
                    n if MAPS.contains(&n) => {
                        let value = args.get(1).copied().unwrap_or(UNKNOWN);
                        self.cx.ty(Ty::Map(first, value))
                    }
                    "ReturnType" => self.cx.call(first, &[]),
                    _ => self.cx.wrap(base, |b| Ty::Applied(b, args.into())),
                }
            }
            "predefined_type" => match self.cx.text(node) {
                "any" | "unknown" | "object" => UNKNOWN,
                "void" | "never" => NOTHING,
                _ => EXTERNAL,
            },
            "literal_type" => match children(node).first().map(|c| c.kind()) {
                Some("null" | "undefined") => NOTHING,
                _ => EXTERNAL,
            },
            "template_literal_type" | "index_type_query" => {
                self.type_args(node);
                EXTERNAL
            }
            "this_type" | "this" => self.this,
            "array_type" => {
                let item = self.type_args(node).first().copied().unwrap_or(UNKNOWN);
                self.cx.seq(item)
            }
            "union_type" | "intersection_type" => {
                let mut parts = Vec::new();
                for part in children(node) {
                    self.anonymous = owner;
                    parts.push(self.type_of(part));
                }
                self.anonymous = None;
                self.cx.union(parts)
            }
            "conditional_type" => {
                for name in ["left", "right"] {
                    if let Some(part) = field(node, name) {
                        self.type_of(part);
                    }
                }
                let yes = field(node, "consequence").map_or(UNKNOWN, |n| self.type_of(n));
                let no = field(node, "alternative").map_or(UNKNOWN, |n| self.type_of(n));
                self.cx.union([yes, no])
            }
            "infer_type" => {
                if let Some(name) = children(node).first() {
                    let sym = self.cx.node_sym(*name);
                    self.type_params.push((sym, UNKNOWN));
                }
                UNKNOWN
            }
            "tuple_type" => {
                let parts = self.type_args(node);
                self.cx.ty(Ty::Tuple(parts.into()))
            }
            "tuple_parameter" | "optional_tuple_parameter" => {
                field(node, "type").map_or(UNKNOWN, |t| self.type_of(t))
            }
            "function_type" | "constructor_type" => {
                let types = self.type_params.len();
                self.type_parameters(node);
                let mut params = Vec::new();
                for param in field(node, "parameters").map(children).unwrap_or_default() {
                    if field(param, "pattern").is_some_and(|p| p.kind() == "this") {
                        continue;
                    }
                    let ty = field(param, "type").map_or(UNKNOWN, |t| self.type_of(t));
                    params.push(ty);
                }
                let ret = field(node, "return_type").or_else(|| field(node, "type"));
                let ret = ret.map_or(UNKNOWN, |t| self.type_of(t));
                self.type_params.truncate(types);
                self.cx.ty(Ty::Fn(params.into(), ret))
            }
            "type_query" => children(node).first().map_or(UNKNOWN, |c| self.visit(*c)),
            "type_predicate" => {
                if let Some(ty) = field(node, "type") {
                    self.type_of(ty);
                }
                EXTERNAL
            }
            "lookup_type" => {
                let parts = children(node);
                let [object, key] = parts.as_slice() else {
                    return UNKNOWN;
                };
                let object = self.type_of(*object);
                self.type_of(*key);
                match literal(self.cx.text(*key)).map(str::to_string) {
                    Some(key) => {
                        let key = self.cx.sym(&key);
                        self.cx.attr(object, key)
                    }
                    None => UNKNOWN,
                }
            }
            "object_type" => match self.anonymous.take() {
                Some(def) => {
                    self.type_members(node, def);
                    self.cx.ty(Ty::SelfInst(def))
                }
                None => {
                    for member in children(node) {
                        for part in children(member) {
                            match part.kind() {
                                "type_annotation" => {
                                    self.type_of(part);
                                }
                                "formal_parameters" => {
                                    for param in children(part) {
                                        if let Some(ty) = field(param, "type") {
                                            self.type_of(ty);
                                        }
                                    }
                                }
                                "mapped_type_clause" => {
                                    let name = field(part, "name").map(|n| self.cx.node_sym(n));
                                    self.type_params.extend(name.map(|n| (n, UNKNOWN)));
                                    if let Some(ty) = field(part, "type") {
                                        self.type_of(ty);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    UNKNOWN
                }
            },
            _ => {
                self.type_args(node);
                UNKNOWN
            }
        }
    }

    fn type_name(&mut self, node: Node<'t>) -> TyId {
        let sym = self.cx.node_sym(node);
        if let Some((_, ty)) = self.type_params.iter().rev().find(|(s, _)| *s == sym) {
            return *ty;
        }
        // Types and values have separate names: a variable does not hide a type.
        let local = self.cx.local(sym);
        let ty = match local {
            Some(ty) if matches!(self.cx.ty_of(ty), Ty::Def(_) | Ty::Import(_)) => ty,
            _ => {
                let encl = self.cx.encl;
                self.cx.ty(Ty::Name(sym, encl))
            }
        };
        self.cx.refer(sym, ty, RefKind::Type, node, NO_ARGS);
        self.cx.wrap(ty, Ty::Inst)
    }
}

/// The object literal that an initialiser evaluates to.
fn object_in(value: Node) -> Option<Node> {
    let mut node = unwrapped(value);
    while node.kind() == "assignment_expression" {
        node = unwrapped(field(node, "right")?);
    }
    (node.kind() == "object").then_some(node)
}

/// Whether control never runs past the end of a statement.
fn leaves(statement: Node) -> bool {
    match statement.kind() {
        "statement_block" => children(statement).last().is_some_and(|s| leaves(*s)),
        kind => matches!(
            kind,
            "return_statement" | "throw_statement" | "continue_statement" | "break_statement"
        ),
    }
}
