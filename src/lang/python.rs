//! Python extraction.

use super::*;

pub fn walk(cx: &mut Cx, root: Node) {
    let mut w = Walker {
        cx,
        class: None,
        fields: FxHashMap::default(),
        deferred: Vec::new(),
        comprehensions: 0,
    };
    w.block(root);
    w.run_deferred();
}

/// A function body put off until its enclosing scope is complete.
struct Pending<'t> {
    node: Node<'t>,
    def: u32,
    class: Option<u32>,
    cur: Option<u32>,
    encl: u32,
}

struct Walker<'c, 's, 't> {
    cx: &'c mut Cx<'s>,
    class: Option<u32>,
    /// Attributes known for each class so far.
    fields: FxHashMap<(u32, Sym), u32>,
    deferred: Vec<Pending<'t>>,
    /// How many comprehensions surround the current expression.
    comprehensions: usize,
}

const CONTAINERS: &[&str] = &[
    "list",
    "List",
    "set",
    "Set",
    "frozenset",
    "FrozenSet",
    "Sequence",
    "MutableSequence",
    "Iterable",
    "Iterator",
    "AsyncIterator",
    "AsyncIterable",
    "Collection",
    "Generator",
    "AsyncGenerator",
    "Deque",
    "deque",
    "AbstractSet",
    "Awaitable",
    "Coroutine",
];
const MAPS: &[&str] = &[
    "dict",
    "Dict",
    "Mapping",
    "MutableMapping",
    "DefaultDict",
    "defaultdict",
    "OrderedDict",
];
/// Generic forms that stand for their first argument.
const TRANSPARENT: &[&str] = &["Annotated", "Final", "ClassVar", "Required", "NotRequired"];

impl<'t> Walker<'_, '_, 't> {
    fn block(&mut self, node: Node<'t>) {
        for child in children(node) {
            self.stmt(child);
        }
    }

    fn run_deferred(&mut self) {
        for p in std::mem::take(&mut self.deferred) {
            let outer = (self.class, self.cx.cur, self.cx.encl);
            (self.class, self.cx.cur, self.cx.encl) = (p.class, p.cur, p.encl);
            self.body(p.node, p.def);
            (self.class, self.cx.cur, self.cx.encl) = outer;
        }
    }

    fn stmt(&mut self, node: Node<'t>) {
        if self.cx.depth >= MAX_DEPTH {
            return;
        }
        self.cx.depth += 1;
        self.stmt_inner(node);
        self.cx.depth -= 1;
    }

    fn stmt_inner(&mut self, node: Node<'t>) {
        match node.kind() {
            "class_definition" => self.class(node, node),
            "function_definition" => {
                self.function(node, node, &[]);
            }
            "decorated_definition" => {
                let decorators: Vec<Node> = children(node)
                    .into_iter()
                    .filter(|c| c.kind() == "decorator")
                    .collect();
                let mut wrapped = NOTHING;
                for d in &decorators {
                    let value = children(*d).first().map_or(UNKNOWN, |c| self.expr(*c));
                    let value = self.cx.call(value, &[]);
                    wrapped = self.cx.union([wrapped, value]);
                }
                if let Some(def) = field(node, "definition") {
                    if def.kind() == "class_definition" {
                        self.class(def, node);
                    } else {
                        let index = self.function(def, node, &decorators);
                        if let Some(index) = index {
                            self.cx.def_mut(index).decorated = wrapped;
                        }
                    }
                }
            }
            "import_statement" | "import_from_statement" | "future_import_statement" => {
                self.import(node);
            }
            "expression_statement" => self.exprs(node),
            "assignment" | "augmented_assignment" => {
                self.expr(node);
            }
            "return_statement" => {
                let ty = children(node).first().map_or(NOTHING, |c| self.expr(*c));
                self.cx.top().returns.push(ty);
            }
            "if_statement" => self.if_statement(node),
            "while_statement" => {
                let before = self.cx.snapshot();
                if let Some(c) = field(node, "condition") {
                    self.expr(c);
                    self.narrow(c, true);
                }
                self.field_block(node, "body");
                self.cx.join(before);
                self.field_block(node, "alternative");
            }
            "for_statement" => {
                let iterable = field(node, "right").map_or(UNKNOWN, |r| self.expr(r));
                let before = self.cx.snapshot();
                let item = self.cx.wrap(iterable, Ty::Elem);
                if let Some(left) = field(node, "left") {
                    self.bind(left, item, None);
                }
                self.field_block(node, "body");
                self.cx.join(before);
                self.field_block(node, "alternative");
            }
            "with_statement" => {
                for clause in children(node) {
                    match clause.kind() {
                        "with_clause" => {
                            for item in children(clause) {
                                self.with_item(item);
                            }
                        }
                        _ => self.block(clause),
                    }
                }
            }
            "try_statement" => {
                let before = self.cx.snapshot();
                self.field_block(node, "body");
                let after = self.cx.snapshot();
                let mut paths = Vec::new();
                for clause in children(node).into_iter().skip(1) {
                    match clause.kind() {
                        "except_clause" | "except_group_clause" => {
                            self.cx.restore(after.clone());
                            self.cx.join(before.clone());
                            self.except(clause);
                            if !leaves(clause) {
                                paths.push(self.cx.snapshot());
                            }
                            self.cx.restore(after.clone());
                        }
                        "else_clause" => self.block(clause),
                        "finally_clause" => {
                            for path in paths.drain(..) {
                                self.cx.join(path);
                            }
                            self.block(clause);
                        }
                        _ => {}
                    }
                }
                for path in paths {
                    self.cx.join(path);
                }
            }
            "match_statement" => {
                let subject = field(node, "subject");
                if let Some(s) = subject {
                    self.expr(s);
                }
                self.field_block(node, "body");
            }
            "case_clause" => {
                let before = self.cx.snapshot();
                for child in children(node) {
                    match child.kind() {
                        "case_pattern" => self.pattern(child),
                        "block" => self.block(child),
                        _ => self.exprs(child),
                    }
                }
                self.cx.join(before);
            }
            "assert_statement" => {
                for child in children(node) {
                    self.expr(child);
                    self.narrow(child, true);
                }
            }
            "global_statement" => {
                for name in children(node) {
                    self.cx.use_name(name, RefKind::Value, NO_ARGS);
                }
            }
            "nonlocal_statement" | "comment" => {}
            "block" | "else_clause" | "finally_clause" | "module" => self.block(node),
            "type_alias_statement" => {
                let parts = children(node);
                if let [left, right, ..] = parts.as_slice() {
                    let ty = self.annotation(*right);
                    let name = children(*left).first().copied().unwrap_or(*left);
                    if self.cx.at_top() || self.at_class_level() {
                        let def = self.cx.define(Kind::Type, name, node);
                        self.cx.sign(def, node, node.end_byte());
                        self.cx.def_mut(def).ty = ty;
                    }
                }
            }
            // `raise`, `delete` and the like: just the expressions in them.
            kind if kind.ends_with("_statement") => self.exprs(node),
            _ => {
                self.expr(node);
            }
        }
    }

    fn at_class_level(&self) -> bool {
        self.class.is_some() && self.class == self.cx.cur
    }

    fn field_block(&mut self, node: Node<'t>, name: &str) {
        for child in fields(node, name) {
            self.stmt(child);
        }
    }

    fn exprs(&mut self, node: Node<'t>) {
        for child in children(node) {
            self.expr(child);
        }
    }

    fn if_statement(&mut self, node: Node<'t>) {
        let condition = field(node, "condition");
        if let Some(c) = condition {
            self.expr(c);
        }
        let before = self.cx.snapshot();
        let mut paths = Vec::new();
        if let Some(c) = condition {
            self.narrow(c, true);
        }
        if let Some(body) = field(node, "consequence") {
            self.stmt(body);
            if !leaves(body) {
                paths.push(self.cx.snapshot());
            }
        }
        self.cx.restore(before);
        if let Some(c) = condition {
            self.narrow(c, false);
        }
        let mut open = true;
        for clause in fields(node, "alternative") {
            if clause.kind() == "elif_clause" {
                let condition = field(clause, "condition");
                if let Some(c) = condition {
                    self.expr(c);
                }
                let before = self.cx.snapshot();
                if let Some(c) = condition {
                    self.narrow(c, true);
                }
                if let Some(body) = field(clause, "consequence") {
                    self.stmt(body);
                    if !leaves(body) {
                        paths.push(self.cx.snapshot());
                    }
                }
                self.cx.restore(before);
                if let Some(c) = condition {
                    self.narrow(c, false);
                }
            } else {
                self.stmt(clause);
                open = !leaves(clause);
            }
        }
        if !open && !paths.is_empty() {
            let first = paths.remove(0);
            self.cx.restore(first);
        }
        for path in paths {
            self.cx.join(path);
        }
    }

    /// Applies what a condition says about the type of local names.
    fn narrow(&mut self, condition: Node<'t>, holds: bool) {
        match condition.kind() {
            "parenthesized_expression" => {
                if let Some(inner) = children(condition).first() {
                    self.narrow(*inner, holds);
                }
            }
            "not_operator" => {
                if let Some(inner) = field(condition, "argument") {
                    self.narrow(inner, !holds);
                }
            }
            "boolean_operator" => {
                let and = child_of(condition, "and").is_some();
                if and == holds {
                    for side in ["left", "right"] {
                        if let Some(part) = field(condition, side) {
                            self.narrow(part, holds);
                        }
                    }
                }
            }
            "call" if holds => {
                let is_check =
                    field(condition, "function").is_some_and(|f| self.cx.text(f) == "isinstance");
                let args = field(condition, "arguments").map(children);
                if let (true, Some([subject, class])) = (is_check, args.as_deref()) {
                    let ty = self.instances(*class);
                    self.cx.narrow_to(*subject, ty);
                }
            }
            _ => {}
        }
    }

    /// Instances of the class or tuple of classes that an expression names.
    fn instances(&mut self, node: Node<'t>) -> TyId {
        if node.kind() == "tuple" {
            let parts: Vec<TyId> = children(node).iter().map(|c| self.instances(*c)).collect();
            return self.cx.union(parts);
        }
        let class = self.quiet(node);
        self.cx.wrap(class, Ty::Inst)
    }

    /// Value of an expression whose uses were already recorded.
    fn quiet(&mut self, node: Node<'t>) -> TyId {
        let (refs, surface) = (self.cx.refs.len(), self.cx.surface.len());
        let ty = self.expr(node);
        self.cx.refs.truncate(refs);
        self.cx.surface.truncate(surface);
        ty
    }

    fn with_item(&mut self, item: Node<'t>) {
        let Some(value) = field(item, "value") else {
            return self.exprs(item);
        };
        if value.kind() == "as_pattern" {
            let parts = children(value);
            let ty = parts.first().map_or(UNKNOWN, |v| self.expr(*v));
            let entered = self.cx.wrap(ty, Ty::Enter);
            if let Some(alias) = field(value, "alias") {
                self.bind_alias(alias, entered);
            }
        } else {
            self.expr(value);
        }
    }

    fn bind_alias(&mut self, alias: Node<'t>, ty: TyId) {
        match children(alias).first() {
            Some(target) if alias.kind() == "as_pattern_target" => self.bind(*target, ty, None),
            _ => self.bind(alias, ty, None),
        }
    }

    fn except(&mut self, clause: Node<'t>) {
        for child in children(clause) {
            match child.kind() {
                "block" => self.block(child),
                "as_pattern" => {
                    let parts = children(child);
                    if let Some(class) = parts.first() {
                        self.expr(*class);
                        let ty = self.instances(*class);
                        if let Some(alias) = field(child, "alias") {
                            self.bind_alias(alias, ty);
                        }
                    }
                }
                _ => {
                    self.expr(child);
                }
            }
        }
    }

    /// Names in a `case` pattern: classes are used, bare names are bound.
    fn pattern(&mut self, node: Node<'t>) {
        match node.kind() {
            "class_pattern" => {
                for (i, child) in children(node).into_iter().enumerate() {
                    if i == 0 {
                        self.dotted(child);
                    } else {
                        self.pattern(child);
                    }
                }
            }
            "dotted_name" => {
                let parts = children(node);
                if let [name] = parts.as_slice() {
                    let sym = self.cx.node_sym(*name);
                    if self.cx.in_function() {
                        self.cx.assign(sym, UNKNOWN);
                    }
                } else {
                    self.dotted(node);
                }
            }
            "identifier" => {
                let sym = self.cx.node_sym(node);
                if self.cx.in_function() {
                    self.cx.assign(sym, UNKNOWN);
                }
            }
            _ => {
                for child in children(node) {
                    self.pattern(child);
                }
            }
        }
    }

    fn dotted(&mut self, node: Node<'t>) -> TyId {
        let mut ty = UNKNOWN;
        for (i, part) in children(node).into_iter().enumerate() {
            ty = if i == 0 {
                self.cx.use_name(part, RefKind::Type, NO_ARGS)
            } else {
                self.cx.use_attr(ty, part, RefKind::Type, NO_ARGS)
            };
        }
        ty
    }

    fn import(&mut self, node: Node<'t>) {
        let local = self.cx.in_function();
        let (mut module, mut level) = (String::new(), 0u8);
        let from = field(node, "module_name");
        if let Some(m) = from {
            let text = self.cx.text(m);
            let rest = text.trim_start_matches(['.', ' ']);
            level = text[..text.len() - rest.len()]
                .bytes()
                .filter(|b| *b == b'.')
                .count()
                .min(255) as u8;
            module = rest.split_whitespace().collect();
        } else if node.kind() == "future_import_statement" {
            return;
        }
        let module = self.cx.sym(&module);
        if child_of(node, "wildcard_import").is_some() {
            let star = self.cx.sym("*");
            self.add_import(node, module, level, What::All, star, local);
            return;
        }
        for item in fields(node, "name") {
            let (path, alias) = match item.kind() {
                "aliased_import" => (field(item, "name").unwrap_or(item), field(item, "alias")),
                _ => (item, None),
            };
            let text: String = self.cx.text(path).split_whitespace().collect();
            let name = self.cx.sym(&text);
            if from.is_some() {
                let alias = alias.map_or(name, |a| self.cx.node_sym(a));
                self.add_import(path, module, level, What::Item(name), alias, local);
            } else if let Some(alias) = alias {
                let alias = self.cx.node_sym(alias);
                self.add_import(path, name, 0, What::Module, alias, local);
            } else {
                // `import a.b` binds `a`; the rest is reached through it.
                let first = text.split('.').next().unwrap_or("").to_string();
                let first = self.cx.sym(&first);
                self.add_import(path, first, 0, What::Module, first, local);
            }
        }
    }

    fn add_import(
        &mut self,
        node: Node,
        module: Sym,
        level: u8,
        what: What,
        alias: Sym,
        local: bool,
    ) {
        let index = self.cx.imports.len() as u32;
        let class_level = self.at_class_level();
        self.cx.imports.push(Import {
            module,
            level,
            what,
            alias,
            encl: self.cx.encl,
            local: local || class_level,
            reexport: true,
            binds: true,
            line: line_of(node),
        });
        let ty = self.cx.ty(Ty::Import(index));
        if let What::Item(name) = what {
            self.cx.refer(name, ty, RefKind::Import, node, NO_ARGS);
        }
        if (local || class_level) && what != What::All {
            self.cx.assign(alias, ty);
        }
    }

    fn class(&mut self, node: Node<'t>, outer: Node<'t>) {
        let Some(name) = field(node, "name") else {
            return;
        };
        let mut bases = Vec::new();
        let mut metaclass = NOTHING;
        for base in field(node, "superclasses")
            .map(children)
            .unwrap_or_default()
        {
            match base.kind() {
                "keyword_argument" => {
                    let value = field(base, "value").map_or(UNKNOWN, |v| self.expr(v));
                    if field(base, "name").is_some_and(|n| self.cx.text(n) == "metaclass") {
                        metaclass = value;
                    }
                }
                _ => {
                    let first = self.cx.refs.len();
                    let ty = self.expr(base);
                    bases.push(ty);
                    // `Base[T]` inherits from Base only.
                    let target = match self.cx.ty_of(ty) {
                        Ty::Index(head) => *head,
                        _ => ty,
                    };
                    for r in &mut self.cx.refs[first..] {
                        if r.target == target {
                            r.kind = RefKind::Inherit;
                        }
                    }
                }
            }
        }
        let def = self.cx.define(Kind::Class, name, outer);
        let end = field(node, "body").map_or(node.end_byte(), |b| header_end(node, b));
        self.cx.sign(def, node, end);
        self.cx.def_mut(def).bases = bases;
        self.cx.def_mut(def).ty = metaclass;
        self.cx.flag(def, flag::EXPORTED);
        self.name_local(name, def);
        let outer_class = self.class.replace(def);
        if let Some(body) = field(node, "body") {
            let (cur, encl) = (self.cx.cur, self.cx.encl);
            (self.cx.cur, self.cx.encl) = (Some(def), def + 1);
            // Class bodies see their own names, but functions in them do not.
            self.cx.enter_function();
            self.block(body);
            self.cx.leave_function();
            (self.cx.cur, self.cx.encl) = (cur, encl);
        }
        self.class = outer_class;
    }

    /// Makes a class or function visible to the code around it.
    fn name_local(&mut self, name: Node, def: u32) {
        if self.cx.in_function() {
            let sym = self.cx.node_sym(name);
            let ty = self.cx.ty(Ty::Def(def));
            self.cx.assign(sym, ty);
        }
    }

    fn function(
        &mut self,
        node: Node<'t>,
        outer: Node<'t>,
        decorators: &[Node<'t>],
    ) -> Option<u32> {
        let name = field(node, "name")?;
        let class = self.class.filter(|_| self.at_class_level());
        let kind = if class.is_some() {
            Kind::Method
        } else {
            Kind::Function
        };
        let def = self.cx.define(kind, name, outer);
        let end = field(node, "body").map_or(node.end_byte(), |b| header_end(node, b));
        self.cx.sign(def, node, end);
        self.cx.flag(def, flag::EXPORTED);
        for d in decorators {
            let text = self.cx.text(*d).trim_start_matches('@').trim();
            let last = text.split('(').next().unwrap_or(text);
            let last = last.rsplit('.').next().unwrap_or(last).trim();
            if last == "overload" {
                self.cx.flag(def, flag::DECL);
            } else if last == "staticmethod" {
                self.cx.flag(def, flag::STATIC);
            } else if last.contains("property") || matches!(last, "setter" | "getter" | "deleter") {
                self.cx.flag(def, flag::PROPERTY);
            }
        }
        let is_classmethod = decorators
            .iter()
            .any(|d| self.cx.text(*d).contains("classmethod"));
        endpoints::python_decorators(self.cx, def, decorators);
        // The function is evaluated later, but defaults and annotations now.
        let params = self.params(
            node,
            def,
            class,
            is_classmethod || self.cx.text(name) == "__new__",
        );
        self.cx.def_mut(def).params = params.iter().map(|p| p.1).collect();
        if let Some(ret) = field(node, "return_type") {
            let ty = self.annotation(ret);
            self.cx.def_mut(def).ty = ty;
            self.cx.flag(def, flag::TYPED);
        }
        self.name_local(name, def);
        let pending = Pending {
            node,
            def,
            class: self.class,
            cur: self.cx.cur,
            encl: self.cx.encl,
        };
        self.deferred.push(pending);
        Some(def)
    }

    /// Walks a function whose definition was already recorded.
    fn body(&mut self, node: Node<'t>, def: u32) {
        let Some(body) = field(node, "body") else {
            return;
        };
        let is_method = self.cx.defs[def as usize].kind == Kind::Method;
        let class = self.class.filter(|_| is_method);
        let types = self.cx.defs[def as usize].params.clone();
        let outer_cur = self.cx.cur.replace(def);
        let outer_deferred = std::mem::take(&mut self.deferred);
        self.cx.enter_function();
        // Every name assigned here is local, even above its assignment.
        let globals = self.predeclare(body);
        for (param, ty) in param_names(node).into_iter().zip(types) {
            let sym = self.cx.node_sym(param);
            self.cx.assign(sym, ty);
        }
        for sym in globals {
            self.cx.top().env.remove(&sym);
            self.cx.top().seen.remove(&sym);
        }
        self.class = class.or(self.class);
        self.block(body);
        self.run_deferred();
        let frame = self.cx.leave_function();
        self.deferred = outer_deferred;
        self.cx.cur = outer_cur;
        if !self.cx.defs[def as usize].has(flag::TYPED) {
            let ty = if frame.yields.is_empty() {
                self.cx.union(frame.returns)
            } else {
                let item = self.cx.union(frame.yields);
                self.cx.seq(item)
            };
            self.cx.def_mut(def).ty = ty;
        }
    }

    /// Marks names assigned in a body as local and returns the global ones.
    fn predeclare(&mut self, body: Node<'t>) -> Vec<Sym> {
        let mut globals = Vec::new();
        let mut stack = vec![body];
        while let Some(node) = stack.pop() {
            match node.kind() {
                "function_definition" | "class_definition" => {
                    if let Some(name) = field(node, "name") {
                        self.predeclare_name(name);
                    }
                    continue;
                }
                "lambda" => continue,
                "list_comprehension"
                | "set_comprehension"
                | "dictionary_comprehension"
                | "generator_expression" => {
                    // Only `:=` reaches out of a comprehension.
                    let mut inside = children(node);
                    while let Some(part) = inside.pop() {
                        if part.kind() == "named_expression"
                            && let Some(name) = field(part, "name")
                        {
                            self.predeclare_name(name);
                        }
                        inside.extend(children(part));
                    }
                    continue;
                }
                "global_statement" | "nonlocal_statement" => {
                    for name in children(node) {
                        globals.push(self.cx.node_sym(name));
                    }
                    continue;
                }
                "assignment" | "augmented_assignment" | "for_statement" => {
                    if let Some(left) = field(node, "left") {
                        self.predeclare_target(left);
                    }
                }
                "named_expression" => {
                    if let Some(name) = field(node, "name") {
                        self.predeclare_name(name);
                    }
                }
                "as_pattern_target" => self.predeclare_target(node),
                _ => {}
            }
            stack.extend(children(node));
        }
        globals
    }

    fn predeclare_target(&mut self, node: Node<'t>) {
        match node.kind() {
            "identifier" => self.predeclare_name(node),
            "pattern_list" | "tuple_pattern" | "list_pattern" | "tuple" | "list"
            | "list_splat_pattern" | "as_pattern_target" => {
                for child in children(node) {
                    self.predeclare_target(child);
                }
            }
            _ => {}
        }
    }

    fn predeclare_name(&mut self, node: Node) {
        let sym = self.cx.node_sym(node);
        self.cx.top().env.insert(sym, NOTHING);
        self.cx.top().seen.entry(sym).or_default();
    }

    /// Records annotations and defaults, and gives each parameter's type.
    fn params(
        &mut self,
        node: Node<'t>,
        def: u32,
        class: Option<u32>,
        first_is_class: bool,
    ) -> Vec<(Node<'t>, TyId)> {
        let is_static = self.cx.defs[def as usize].has(flag::STATIC);
        let mut out = Vec::new();
        for param in field(node, "parameters").map(children).unwrap_or_default() {
            let annotation = field(param, "type").map(|t| self.annotation(t));
            // Kept by the function, although worked out where it is defined.
            let outer = self.cx.cur.replace(def);
            let default = field(param, "value").map(|v| self.expr(v));
            self.cx.cur = outer;
            let Some(name) = param_name(param) else {
                continue;
            };
            let mut ty = annotation.unwrap_or(UNKNOWN);
            if let (Some(class), true, false) = (class, out.is_empty(), is_static) {
                ty = self.cx.ty(if first_is_class {
                    Ty::SelfClass(class)
                } else {
                    Ty::SelfInst(class)
                });
            } else if annotation.is_none()
                && let Some(d) = default
                && !matches!(d, NOTHING | EXTERNAL)
            {
                ty = self.cx.union([d, UNKNOWN]);
            }
            match splat(param) {
                Some("list_splat_pattern") => ty = self.cx.seq(ty),
                Some(_) => ty = self.cx.ty(Ty::Map(EXTERNAL, ty)),
                None => {}
            }
            out.push((name, ty));
        }
        out
    }

    /// The value that something annotated this way holds.
    fn annotation(&mut self, node: Node<'t>) -> TyId {
        if self.cx.depth >= MAX_DEPTH {
            return UNKNOWN;
        }
        self.cx.depth += 1;
        let ty = self.annotation_inner(node);
        self.cx.depth -= 1;
        ty
    }

    fn annotation_inner(&mut self, node: Node<'t>) -> TyId {
        match node.kind() {
            "type" | "parenthesized_expression" => match children(node).first() {
                Some(inner) => self.annotation(*inner),
                None => UNKNOWN,
            },
            "identifier" => {
                let class = self.cx.use_name(node, RefKind::Type, NO_ARGS);
                if let ("Self", Some(class)) = (self.cx.text(node), self.class) {
                    return self.cx.ty(Ty::SelfInst(class));
                }
                if self.cx.text(node) == "Any" {
                    return UNKNOWN;
                }
                self.cx.wrap(class, Ty::Inst)
            }
            "attribute" => {
                let object = field(node, "object").map_or(UNKNOWN, |o| self.expr(o));
                let Some(name) = field(node, "attribute") else {
                    return UNKNOWN;
                };
                let class = self.cx.use_attr(object, name, RefKind::Type, NO_ARGS);
                self.cx.wrap(class, Ty::Inst)
            }
            "none" => NOTHING,
            "string" => self.quoted_annotation(node),
            "binary_operator" | "union_type" => {
                let parts: Vec<TyId> = children(node).iter().map(|c| self.annotation(*c)).collect();
                self.cx.union(parts)
            }
            "subscript" => {
                let Some(head) = field(node, "value") else {
                    return UNKNOWN;
                };
                let args = fields(node, "subscript");
                self.generic(head, &args)
            }
            "generic_type" => {
                let parts = children(node);
                let Some(head) = parts.first() else {
                    return UNKNOWN;
                };
                let args = parts.get(1).map(|p| children(*p)).unwrap_or_default();
                self.generic(*head, &args)
            }
            "list" => {
                // The parameters of a Callable.
                let parts: Vec<TyId> = children(node).iter().map(|c| self.annotation(*c)).collect();
                self.cx.ty(Ty::Tuple(parts.into()))
            }
            "ellipsis" | "integer" | "true" | "false" | "unary_operator" => EXTERNAL,
            _ => self.expr(node),
        }
    }

    fn generic(&mut self, head: Node<'t>, args: &[Node<'t>]) -> TyId {
        let base = self.annotation(head);
        let name = self.cx.text(head).rsplit('.').next().unwrap_or("");
        if name == "Literal" {
            return EXTERNAL;
        }
        let args: Vec<TyId> = args.iter().map(|a| self.annotation(*a)).collect();
        let first = args.first().copied().unwrap_or(UNKNOWN);
        match name {
            "Optional" | "Union" => self.cx.union(args),
            "Type" | "type" => match self.cx.ty_of(first) {
                Ty::Inst(class) => *class,
                _ => first,
            },
            "Callable" => {
                let ret = args.last().copied().unwrap_or(UNKNOWN);
                let params = match self.cx.ty_of(first) {
                    Ty::Tuple(params) => params.clone(),
                    _ => Box::default(),
                };
                self.cx.ty(Ty::Fn(params, ret))
            }
            "tuple" | "Tuple" => self.cx.ty(Ty::Tuple(args.into())),
            "Awaitable" | "Coroutine" => {
                let last = args.last().copied().unwrap_or(UNKNOWN);
                self.cx.seq(last)
            }
            n if TRANSPARENT.contains(&n) => first,
            n if CONTAINERS.contains(&n) => self.cx.seq(first),
            n if MAPS.contains(&n) => {
                let value = args.get(1).copied().unwrap_or(UNKNOWN);
                self.cx.ty(Ty::Map(first, value))
            }
            _ => base,
        }
    }

    /// An annotation written as a string, such as `"Foo | None"`.
    fn quoted_annotation(&mut self, node: Node<'t>) -> TyId {
        let Some(content) = child_of(node, "string_content") else {
            return UNKNOWN;
        };
        let parsed = parse(Lang::Python, self.cx.src, Some(content.range()));
        let Some(parsed) = parsed.filter(|t| !t.root_node().has_error()) else {
            return UNKNOWN;
        };
        let statement = children(parsed.root_node()).first().copied();
        let inner = statement.and_then(|s| children(s).first().copied());
        let mut walker = Walker {
            cx: self.cx,
            class: self.class,
            fields: FxHashMap::default(),
            deferred: Vec::new(),
            comprehensions: 0,
        };
        inner.map_or(UNKNOWN, |inner| walker.annotation(inner))
    }

    /// Gives `target` the value `ty`.
    fn bind(&mut self, target: Node<'t>, ty: TyId, statement: Option<Node<'t>>) {
        match target.kind() {
            "identifier" => {
                let sym = self.cx.node_sym(target);
                if self.at_class_level() {
                    let class = self.class.unwrap_or_default();
                    self.member(class, sym, target, ty, statement, Kind::Field);
                    return;
                }
                if self.cx.in_function() {
                    if self.cx.top().env.contains_key(&sym) {
                        self.cx.assign(sym, ty);
                        return;
                    }
                    if self.cx.top().seen.contains_key(&sym) || self.cx.cur.is_none() {
                        return self.cx.assign(sym, ty);
                    }
                    // Declared global or nonlocal.
                    self.cx.use_name(target, RefKind::Value, NO_ARGS);
                    return;
                }
                self.member(u32::MAX, sym, target, ty, statement, Kind::Var);
            }
            "attribute" => {
                let object = field(target, "object").map_or(UNKNOWN, |o| self.expr(o));
                let Some(name) = field(target, "attribute") else {
                    return;
                };
                self.cx.widen(target);
                if let Ty::SelfInst(class) | Ty::SelfClass(class) = *self.cx.ty_of(object) {
                    let sym = self.cx.node_sym(name);
                    self.member(class, sym, name, ty, statement, Kind::Field);
                } else {
                    self.cx.use_attr(object, name, RefKind::Value, NO_ARGS);
                }
            }
            "pattern_list" | "tuple_pattern" | "list_pattern" | "tuple" | "list" => {
                for (i, part) in children(target).into_iter().enumerate() {
                    let item = self.cx.wrap(ty, |t| Ty::Nth(t, i.min(255) as u8));
                    self.bind(part, item, None);
                }
            }
            "list_splat_pattern" | "parenthesized_expression" => {
                for part in children(target) {
                    self.bind(part, UNKNOWN, None);
                }
            }
            _ => {
                self.expr(target);
            }
        }
    }

    /// Adds an attribute of `class` (or a module variable for `u32::MAX`), or
    /// records another assignment to one that exists.
    fn member(
        &mut self,
        class: u32,
        sym: Sym,
        name: Node<'t>,
        ty: TyId,
        statement: Option<Node<'t>>,
        kind: Kind,
    ) {
        if let Some(&def) = self.fields.get(&(class, sym)) {
            let target = self.cx.ty(Ty::Def(def));
            self.cx.refer(sym, target, RefKind::Value, name, NO_ARGS);
            if !self.cx.defs[def as usize].has(flag::TYPED) {
                let old = self.cx.defs[def as usize].ty;
                let joined = self.cx.union([old, ty]);
                self.cx.def_mut(def).ty = joined;
            }
            return;
        }
        // A method assigned over, as in `self.run = other`, stays a method.
        if class != u32::MAX
            && let Some(existing) = self.cx.existing_member(class, sym)
        {
            let target = self.cx.ty(Ty::Def(existing));
            self.cx.refer(sym, target, RefKind::Value, name, NO_ARGS);
            return;
        }
        let has_parents = class != u32::MAX && !self.cx.defs[class as usize].bases.is_empty();
        if has_parents && self.cx.in_function() {
            let parent = self.cx.ty(Ty::Super(class));
            let inherited = self.cx.ty(Ty::Part(parent, sym));
            self.cx.refer(sym, inherited, RefKind::Value, name, NO_ARGS);
        }
        let node = statement.unwrap_or(name);
        let def = self.cx.define_as(kind, sym, name, node);
        self.cx.sign(def, node, node.end_byte());
        self.cx.def_mut(def).parent = (class != u32::MAX).then_some(class);
        self.cx.def_mut(def).ty = ty;
        self.cx.flag(def, flag::EXPORTED);
        if statement.is_some_and(|s| field(s, "type").is_some()) {
            self.cx.flag(def, flag::TYPED);
        }
        self.fields.insert((class, sym), def);
        if self.at_class_level() {
            let value = self.cx.ty(Ty::Def(def));
            self.cx.assign(sym, value);
        }
    }

    fn expr(&mut self, node: Node<'t>) -> TyId {
        self.expr_as(node, RefKind::Value, NO_ARGS)
    }

    fn expr_as(&mut self, node: Node<'t>, kind: RefKind, args: u8) -> TyId {
        if self.cx.depth >= MAX_DEPTH {
            return UNKNOWN;
        }
        self.cx.depth += 1;
        let ty = self.expr_inner(node, kind, args);
        self.cx.depth -= 1;
        ty
    }

    fn expr_inner(&mut self, node: Node<'t>, kind: RefKind, args: u8) -> TyId {
        match node.kind() {
            "identifier" => self.cx.use_name(node, kind, args),
            "attribute" => {
                let object = field(node, "object").map_or(UNKNOWN, |o| self.expr(o));
                let Some(name) = field(node, "attribute") else {
                    return UNKNOWN;
                };
                if self.cx.text(name) == "__class__" {
                    return match *self.cx.ty_of(object) {
                        Ty::SelfInst(class) => self.cx.ty(Ty::SelfClass(class)),
                        Ty::Inst(class) => class,
                        _ => UNKNOWN,
                    };
                }
                let ty = self.cx.use_attr(object, name, kind, args);
                self.cx.narrowed(node).unwrap_or(ty)
            }
            "call" => self.call(node),
            "assignment" => {
                let annotated = field(node, "type");
                let ty = annotated.map(|t| self.annotation(t));
                let is_alias = match annotated {
                    Some(t) => self.cx.text(t).ends_with("TypeAlias"),
                    None => self.is_type_form(node),
                };
                if is_alias {
                    return self.alias(node);
                }
                let value = field(node, "right").map(|r| self.expr(r));
                self.public_names(node);
                let ty = ty.or(value).unwrap_or(UNKNOWN);
                if let Some(left) = field(node, "left") {
                    self.bind(left, ty, Some(node));
                }
                ty
            }
            "augmented_assignment" => {
                if let Some(right) = field(node, "right") {
                    self.expr(right);
                }
                self.public_names(node);
                field(node, "left").map_or(UNKNOWN, |l| self.expr(l))
            }
            "named_expression" => {
                let ty = field(node, "value").map_or(UNKNOWN, |v| self.expr(v));
                if let Some(name) = field(node, "name") {
                    // It belongs to the function around the comprehensions.
                    let count = self.cx.frames.len() - self.comprehensions;
                    let inner = self.cx.frames.split_off(count.max(1));
                    self.bind(name, ty, None);
                    self.cx.frames.extend(inner);
                }
                ty
            }
            "lambda" => self.lambda(node, &[]),
            "list_comprehension"
            | "set_comprehension"
            | "generator_expression"
            | "dictionary_comprehension" => self.comprehension(node),
            "string" | "concatenated_string" => {
                let mut stack = children(node);
                while let Some(part) = stack.pop() {
                    match part.kind() {
                        "interpolation" => self.exprs(part),
                        _ => stack.extend(children(part)),
                    }
                }
                EXTERNAL
            }
            "integer" | "float" | "true" | "false" | "ellipsis" => EXTERNAL,
            "none" => NOTHING,
            "list" | "set" => {
                let parts: Vec<TyId> = children(node).iter().map(|c| self.expr(*c)).collect();
                let item = self.cx.union(parts);
                self.cx.seq(item)
            }
            "tuple" | "expression_list" => {
                let parts: Vec<TyId> = children(node).iter().map(|c| self.expr(*c)).collect();
                self.cx.ty(Ty::Tuple(parts.into()))
            }
            "dictionary" => {
                let mut values = Vec::new();
                for pair in children(node) {
                    if let Some(k) = field(pair, "key") {
                        self.expr(k);
                    }
                    match field(pair, "value") {
                        Some(v) => values.push(self.expr(v)),
                        None => {
                            self.exprs(pair);
                            values.push(UNKNOWN);
                        }
                    }
                }
                let value = self.cx.union(values);
                self.cx.ty(Ty::Map(EXTERNAL, value))
            }
            "subscript" => {
                let value = field(node, "value").map_or(UNKNOWN, |v| self.expr(v));
                let keys = fields(node, "subscript");
                for key in &keys {
                    self.expr(*key);
                }
                endpoints::python_subscript(self.cx, node);
                if let ([key], Ty::Tuple(_)) = (keys.as_slice(), self.cx.ty_of(value))
                    && let Ok(i) = self.cx.text(*key).parse::<u8>()
                {
                    return self.cx.ty(Ty::Nth(value, i));
                }
                if keys.iter().any(|k| k.kind() == "slice") {
                    return value;
                }
                self.cx.wrap(value, Ty::Index)
            }
            "conditional_expression" => {
                let parts = children(node);
                let [yes, condition, no] = parts.as_slice() else {
                    self.exprs(node);
                    return UNKNOWN;
                };
                self.expr(*condition);
                let before = self.cx.snapshot();
                self.narrow(*condition, true);
                let yes = self.expr(*yes);
                self.cx.restore(before);
                let no = self.expr(*no);
                self.cx.union([yes, no])
            }
            "boolean_operator" => {
                let left = field(node, "left");
                let l = left.map_or(UNKNOWN, |n| self.expr(n));
                let before = self.cx.snapshot();
                let and = child_of(node, "and").is_some();
                if let Some(left) = left {
                    self.narrow(left, and);
                }
                let r = field(node, "right").map_or(UNKNOWN, |n| self.expr(n));
                self.cx.restore(before);
                self.cx.union([l, r])
            }
            "binary_operator" => {
                let l = field(node, "left").map_or(UNKNOWN, |n| self.expr(n));
                if let Some(right) = field(node, "right") {
                    self.expr(right);
                }
                let method = match field(node, "operator").map(|o| self.cx.text(o)) {
                    Some("+") => "__add__",
                    Some("-") => "__sub__",
                    Some("*") => "__mul__",
                    Some("/") => "__truediv__",
                    Some("|") => "__or__",
                    Some("&") => "__and__",
                    _ => return EXTERNAL,
                };
                let method = self.cx.sym(method);
                let method = self.cx.attr(l, method);
                self.cx.call(method, &[])
            }
            "comparison_operator" | "not_operator" | "unary_operator" => {
                self.exprs(node);
                EXTERNAL
            }
            "await" => {
                let ty = children(node).first().map_or(UNKNOWN, |c| self.expr(*c));
                self.cx.wrap(ty, Ty::Unwrap)
            }
            "yield" => {
                let from = child_of(node, "from").is_some();
                let ty = children(node).first().map_or(NOTHING, |c| self.expr(*c));
                let item = if from { self.cx.wrap(ty, Ty::Elem) } else { ty };
                self.cx.top().yields.push(item);
                UNKNOWN
            }
            "parenthesized_expression" => children(node).first().map_or(UNKNOWN, |c| self.expr(*c)),
            "keyword_argument" => field(node, "value").map_or(UNKNOWN, |v| self.expr(v)),
            "type" => self.annotation(node),
            "ERROR" => {
                // Broken code may still hold whole statements.
                self.block(node);
                UNKNOWN
            }
            k if k.ends_with("_statement") || k.ends_with("_definition") => {
                self.stmt(node);
                UNKNOWN
            }
            _ => {
                self.exprs(node);
                UNKNOWN
            }
        }
    }

    /// `Name = Union[...]` and the like, which only make sense as types.
    fn is_type_form(&self, assignment: Node<'t>) -> bool {
        let head = field(assignment, "right")
            .filter(|r| r.kind() == "subscript" && self.cx.at_top())
            .and_then(|r| field(r, "value"));
        let is_name = field(assignment, "left").is_some_and(|l| l.kind() == "identifier");
        is_name
            && head.is_some_and(|h| {
                let name = self.cx.text(h).rsplit('.').next().unwrap_or("");
                matches!(name, "Union" | "Optional" | "Callable" | "Type" | "Tuple")
                    || (CONTAINERS.contains(&name) || MAPS.contains(&name))
                        && name.starts_with(char::is_uppercase)
            })
    }

    /// `Name: TypeAlias = ...`
    fn alias(&mut self, node: Node<'t>) -> TyId {
        let ty = field(node, "right").map_or(UNKNOWN, |r| self.annotation(r));
        if let Some(name) = field(node, "left") {
            let def = self.cx.define(Kind::Type, name, node);
            self.cx.sign(def, node, node.end_byte());
            self.cx.def_mut(def).ty = ty;
            self.name_local(name, def);
        }
        ty
    }

    /// The strings in `__all__` name things in this module.
    fn public_names(&mut self, assignment: Node<'t>) {
        let is_all = field(assignment, "left").is_some_and(|l| self.cx.text(l) == "__all__");
        if !is_all || self.cx.in_function() {
            return;
        }
        let list = field(assignment, "right");
        let is_list = list.is_some_and(|l| matches!(l.kind(), "list" | "tuple"));
        for item in list.filter(|_| is_list).map(children).unwrap_or_default() {
            match literal(self.cx.text(item)).filter(|_| item.kind() == "string") {
                Some(name) => {
                    let sym = self.cx.sym(name);
                    let ty = self.cx.ty(Ty::Name(sym, 0));
                    self.cx.refer(sym, ty, RefKind::Import, item, NO_ARGS);
                    self.cx.exports.push((sym, ty));
                }
                None => self.open_names(),
            }
        }
        if !is_list {
            self.open_names();
        }
    }

    /// Notes that `__all__` holds more than what can be read here.
    fn open_names(&mut self) {
        let star = self.cx.sym("*");
        self.cx.exports.push((star, UNKNOWN));
    }

    fn call(&mut self, node: Node<'t>) -> TyId {
        if self.cx.text(node).starts_with("__all__.") {
            self.open_names();
        }
        let Some(function) = field(node, "function") else {
            return UNKNOWN;
        };
        let arguments = field(node, "arguments");
        let args = match arguments {
            Some(a) if a.kind() == "argument_list" => children(a),
            Some(a) => vec![a],
            None => Vec::new(),
        };
        let name = self.cx.text(function);
        let is_builtin = function.kind() == "identifier" && {
            let sym = self.cx.sym(name);
            self.cx.local(sym).is_none()
        };
        if is_builtin && name == "super" {
            for arg in &args {
                self.expr(*arg);
            }
            return match self.class {
                Some(class) => self.cx.ty(Ty::Super(class)),
                None => UNKNOWN,
            };
        }
        let count = args.len().min(254) as u8;
        let callee = self.expr_as(function, RefKind::Call, count);
        let mut values: Vec<TyId> = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let keyed = field(*arg, "value").filter(|v| v.kind() == "lambda");
            if let (true, Some(lambda)) = (is_builtin, keyed) {
                // `sorted(items, key=lambda x: ...)`
                let source = values.first().copied().unwrap_or(UNKNOWN);
                let item = self.cx.wrap(source, Ty::Elem);
                values.push(self.lambda(lambda, &[item]));
            } else if arg.kind() == "lambda" {
                let hints: Vec<TyId> = (0..4)
                    .map(|param| {
                        self.cx.wrap(callee, |callee| Ty::ArgOf {
                            callee,
                            arg: i.min(255) as u8,
                            param,
                        })
                    })
                    .collect();
                values.push(self.lambda(*arg, &hints));
            } else {
                values.push(self.expr(*arg));
            }
        }
        endpoints::python_call(self.cx, node, callee, &args);
        let first = values.first().copied().unwrap_or(UNKNOWN);
        if is_builtin {
            match name {
                "type" if args.len() == 1 => {
                    return match *self.cx.ty_of(first) {
                        Ty::SelfInst(class) => self.cx.ty(Ty::SelfClass(class)),
                        Ty::Inst(class) => class,
                        _ => UNKNOWN,
                    };
                }
                "getattr" => return UNKNOWN,
                "list" | "tuple" | "set" | "sorted" | "reversed" | "iter" | "frozenset"
                | "filter" => {
                    let from = if name == "filter" { 1 } else { 0 };
                    let source = values.get(from).copied().unwrap_or(UNKNOWN);
                    let item = self.cx.wrap(source, Ty::Elem);
                    return self.cx.seq(item);
                }
                "next" | "min" | "max" if args.len() == 1 => {
                    return self.cx.wrap(first, Ty::Elem);
                }
                "enumerate" => {
                    let item = self.cx.wrap(first, Ty::Elem);
                    let pair = self.cx.ty(Ty::Tuple(Box::new([EXTERNAL, item])));
                    return self.cx.seq(pair);
                }
                "zip" => {
                    let items: Vec<TyId> =
                        values.iter().map(|v| self.cx.wrap(*v, Ty::Elem)).collect();
                    let tuple = self.cx.ty(Ty::Tuple(items.into()));
                    return self.cx.seq(tuple);
                }
                _ => {}
            }
        }
        match name.rsplit('.').next().unwrap_or(name) {
            // Copies have the type of what they copy.
            "copy" | "deepcopy" if name.starts_with("copy") && !values.is_empty() => first,
            "cast" if values.len() == 2 => {
                let refs = self.cx.refs.len();
                let ty = self.annotation(args[0]);
                if args[0].kind() != "string" {
                    self.cx.refs.truncate(refs);
                }
                ty
            }
            _ => {
                let plain = args.iter().take_while(|a| !is_keyword(**a)).count();
                self.cx.call(callee, &values[..plain])
            }
        }
    }

    fn lambda(&mut self, node: Node<'t>, hints: &[TyId]) -> TyId {
        self.cx.enter_function();
        let mut types = Vec::new();
        for (i, param) in field(node, "parameters")
            .map(children)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
        {
            if let Some(default) = field(param, "value") {
                self.expr(default);
            }
            if let Some(name) = param_name(param) {
                let sym = self.cx.node_sym(name);
                let ty = hints.get(i).copied().unwrap_or(UNKNOWN);
                self.cx.assign(sym, ty);
                types.push(ty);
            }
        }
        let ret = field(node, "body").map_or(UNKNOWN, |b| self.expr(b));
        self.cx.leave_function();
        self.cx.ty(Ty::Fn(types.into(), ret))
    }

    fn comprehension(&mut self, node: Node<'t>) -> TyId {
        self.cx.enter_function();
        self.comprehensions += 1;
        let mut body = None;
        for (i, part) in children(node).into_iter().enumerate() {
            match part.kind() {
                _ if i == 0 => body = Some(part),
                "for_in_clause" => {
                    let iterable = field(part, "right").map_or(UNKNOWN, |r| self.expr(r));
                    let item = self.cx.wrap(iterable, Ty::Elem);
                    if let Some(left) = field(part, "left") {
                        self.predeclare_target(left);
                        self.bind_local(left, item);
                    }
                }
                _ => {
                    self.exprs(part);
                    for condition in children(part) {
                        self.narrow(condition, true);
                    }
                }
            }
        }
        let ty = match body {
            Some(pair) if pair.kind() == "pair" => {
                let key = field(pair, "key").map_or(UNKNOWN, |k| self.expr(k));
                let value = field(pair, "value").map_or(UNKNOWN, |v| self.expr(v));
                self.cx.ty(Ty::Map(key, value))
            }
            Some(item) => {
                let item = self.expr(item);
                self.cx.seq(item)
            }
            None => UNKNOWN,
        };
        self.comprehensions -= 1;
        self.cx.leave_function();
        ty
    }

    /// Binds comprehension targets, which are local even in a class body.
    fn bind_local(&mut self, target: Node<'t>, ty: TyId) {
        if target.kind() == "identifier" {
            let sym = self.cx.node_sym(target);
            self.cx.assign(sym, ty);
        } else {
            for (i, part) in children(target).into_iter().enumerate() {
                let item = self.cx.wrap(ty, |t| Ty::Nth(t, i.min(255) as u8));
                self.bind_local(part, item);
            }
        }
    }
}

fn is_keyword(argument: Node) -> bool {
    matches!(
        argument.kind(),
        "keyword_argument" | "list_splat" | "dictionary_splat"
    )
}

/// Where the header of a definition ends, before the colon.
fn header_end(node: Node, body: Node) -> usize {
    child_of(node, ":").map_or(body.start_byte(), |c| c.start_byte())
}

/// Whether control never runs past the end of a block.
fn leaves(block: Node) -> bool {
    let block = match block.kind() {
        "block" => block,
        _ => match child_of(block, "block") {
            Some(inner) => inner,
            None => return false,
        },
    };
    children(block).last().is_some_and(|last| {
        matches!(
            last.kind(),
            "return_statement" | "raise_statement" | "continue_statement" | "break_statement"
        )
    })
}

fn param_name(param: Node) -> Option<Node> {
    match param.kind() {
        "identifier" => Some(param),
        "default_parameter" | "typed_default_parameter" => {
            field(param, "name").filter(|n| n.kind() == "identifier")
        }
        "typed_parameter" | "list_splat_pattern" | "dictionary_splat_pattern" => {
            children(param).first().and_then(|c| param_name(*c))
        }
        _ => None,
    }
}

fn param_names(function: Node) -> Vec<Node> {
    field(function, "parameters")
        .map(children)
        .unwrap_or_default()
        .into_iter()
        .filter_map(param_name)
        .collect()
}

fn splat(param: Node) -> Option<&'static str> {
    let node = match param.kind() {
        "typed_parameter" => *children(param).first()?,
        _ => param,
    };
    match node.kind() {
        "list_splat_pattern" => Some("list_splat_pattern"),
        "dictionary_splat_pattern" => Some("dictionary_splat_pattern"),
        _ => None,
    }
}
