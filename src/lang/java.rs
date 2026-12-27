//! Java extraction.

use super::*;

pub fn walk(cx: &mut Cx, root: Node) {
    let mut w = Walker {
        cx,
        type_params: Vec::new(),
        selector: UNKNOWN,
        superclass: None,
    };
    for child in children(root) {
        w.visit(child);
    }
}

struct Walker<'c, 's> {
    cx: &'c mut Cx<'s>,
    type_params: Vec<(Sym, TyId)>,
    selector: TyId,
    /// Declared superclass of the innermost class, for `super(...)` calls.
    superclass: Option<TyId>,
}

const SEQUENCES: &[&str] = &[
    "List",
    "ArrayList",
    "LinkedList",
    "Set",
    "HashSet",
    "LinkedHashSet",
    "TreeSet",
    "SortedSet",
    "Collection",
    "Iterable",
    "Iterator",
    "Queue",
    "Deque",
    "ArrayDeque",
    "PriorityQueue",
    "Optional",
    "Stream",
    "CompletableFuture",
    "Future",
    "Supplier",
    "Callable",
    "AtomicReference",
    "ThreadLocal",
    "WeakReference",
    "Flux",
    "Mono",
];
const MAPS: &[&str] = &[
    "Map",
    "HashMap",
    "LinkedHashMap",
    "TreeMap",
    "ConcurrentHashMap",
    "ConcurrentMap",
    "SortedMap",
];

impl<'t> Walker<'_, '_> {
    fn visit(&mut self, node: Node<'t>) -> TyId {
        if self.cx.depth >= MAX_DEPTH {
            return UNKNOWN;
        }
        self.cx.depth += 1;
        let ty = self.visit_inner(node);
        self.cx.depth -= 1;
        ty
    }

    fn visit_all(&mut self, node: Node<'t>) {
        for child in children(node) {
            self.visit(child);
        }
    }

    fn visit_field(&mut self, node: Node<'t>, name: &str) -> TyId {
        field(node, name).map_or(UNKNOWN, |n| self.visit(n))
    }

    fn visit_inner(&mut self, node: Node<'t>) -> TyId {
        endpoints::java_call(self.cx, node);
        match node.kind() {
            "package_declaration" => {
                let name = children(node)
                    .into_iter()
                    .rfind(|c| c.kind().ends_with("identifier"));
                self.cx.package = name.map_or("", |n| self.cx.text(n)).to_string();
                UNKNOWN
            }
            "import_declaration" => {
                self.import(node);
                UNKNOWN
            }
            "class_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "annotation_type_declaration" => {
                self.class(node);
                UNKNOWN
            }
            "method_declaration"
            | "constructor_declaration"
            | "compact_constructor_declaration"
            | "annotation_type_element_declaration" => {
                self.method(node);
                UNKNOWN
            }
            "field_declaration" | "constant_declaration" => {
                self.fields(node);
                UNKNOWN
            }
            "enum_constant" => {
                self.constant(node);
                UNKNOWN
            }
            "switch_expression" => {
                let outer = self.selector;
                self.selector = self.visit_field(node, "condition");
                self.visit_field(node, "body");
                self.selector = outer;
                UNKNOWN
            }
            "switch_label" => {
                for label in children(node) {
                    if label.kind() == "identifier"
                        && self.selector > EXTERNAL
                        && !matches!(self.cx.ty_of(self.selector), Ty::Builtin(_))
                    {
                        self.cx
                            .use_attr(self.selector, label, RefKind::Value, NO_ARGS);
                    } else {
                        self.visit(label);
                    }
                }
                UNKNOWN
            }
            "static_initializer"
            | "constructor_body"
            | "block"
            | "switch_block_statement_group"
            | "switch_rule" => {
                self.cx.enter_block();
                self.visit_all(node);
                self.cx.leave_block();
                UNKNOWN
            }
            "marker_annotation" | "annotation" => {
                self.annotation(node);
                UNKNOWN
            }

            "identifier" => self.cx.use_name(node, RefKind::Value, NO_ARGS),
            "this" => self.own(Ty::SelfInst),
            "super" => self.own(Ty::Super),
            "field_access" => {
                let object_node = field(node, "object");
                let mut object = object_node.map_or(UNKNOWN, |n| self.visit(n));
                if let Some(obj_node) = object_node {
                    object = self.super_qualifier(node, obj_node, object);
                }
                match field(node, "field") {
                    Some(name) if name.kind() == "identifier" => {
                        self.cx.use_attr(object, name, RefKind::Value, NO_ARGS)
                    }
                    Some(name) if name.kind() == "super" => {
                        if let Some(obj_node) = object_node {
                            let text = self.cx.text(obj_node);
                            let last = text.rsplit('.').next().unwrap_or(text);
                            if let Some(def) = self.enclosing_class(last) {
                                return self.cx.ty(Ty::Super(def));
                            }
                        }
                        object
                    }
                    _ => object,
                }
            }
            "scoped_identifier" => {
                let object = self.visit_field(node, "scope");
                field(node, "name").map_or(UNKNOWN, |n| {
                    self.cx.use_attr(object, n, RefKind::Value, NO_ARGS)
                })
            }
            "method_invocation" => self.call(node),
            "explicit_constructor_invocation" => {
                if let Some(object) = field(node, "object") {
                    self.visit(object);
                }
                let args = field(node, "arguments").map(children).unwrap_or_default();
                let values: Vec<_> = args.iter().map(|a| self.visit(*a)).collect();
                let count = args.len().min(254) as u8;
                let is_this = field(node, "constructor")
                    .map_or_else(|| child_of(node, "this").is_some(), |c| c.kind() == "this");
                if is_this {
                    if let Some(class) = self.cx.encl.checked_sub(1) {
                        let sym = self.cx.defs[class as usize].name;
                        let target = self.cx.ty(Ty::SelfClass(class));
                        let made = self.cx.attr(target, sym);
                        let call = self.cx.call(made, &values);
                        self.cx.refer(sym, call, RefKind::Call, node, count);
                    }
                } else if let Some(base) = self.superclass {
                    self.cx.constructor(base, node, &values, count);
                }
                UNKNOWN
            }
            "object_creation_expression" => self.creation(node),
            "method_reference" => {
                let parts = children(node);
                let object = parts.first().map_or(UNKNOWN, |p| self.scope_of(*p));
                if child_of(node, "new").is_some() {
                    self.cx.constructor(object, node, &[], NO_ARGS);
                    let ret = self.cx.wrap(object, Ty::Inst);
                    return self.cx.ty(Ty::Fn(Box::default(), ret));
                }
                match parts
                    .last()
                    .filter(|p| parts.len() > 1 && p.kind() == "identifier")
                {
                    Some(name) => {
                        let callee = self.cx.use_attr(object, *name, RefKind::Call, NO_ARGS);
                        let ret = self.cx.call(callee, &[NOTHING]);
                        self.cx.ty(Ty::Fn(Box::default(), ret))
                    }
                    None => object,
                }
            }
            "lambda_expression" => self.lambda(node, &[]),
            "local_variable_declaration" => {
                self.locals(node);
                UNKNOWN
            }
            "enhanced_for_statement" => {
                let source = self.visit_field(node, "value");
                self.cx.enter_block();
                let item = self.cx.wrap(source, Ty::Elem);
                let ty = self.declared(node, item);
                self.bind(field(node, "name"), ty);
                self.visit_field(node, "body");
                self.cx.leave_block();
                UNKNOWN
            }
            "for_statement" | "try_with_resources_statement" => {
                self.cx.enter_block();
                self.visit_all(node);
                self.cx.leave_block();
                UNKNOWN
            }
            "resource" => {
                let value = self.visit_field(node, "value");
                if field(node, "type").is_some() {
                    let ty = self.declared(node, value);
                    self.bind(field(node, "name"), ty);
                } else {
                    self.visit_all(node);
                }
                UNKNOWN
            }
            "catch_clause" => {
                self.cx.enter_block();
                if let Some(param) = child_of(node, "catch_formal_parameter") {
                    let types = child_of(param, "catch_type")
                        .map(children)
                        .unwrap_or_default();
                    let types: Vec<TyId> = types.iter().map(|t| self.type_of(*t)).collect();
                    let ty = self.cx.union(types);
                    self.bind(field(param, "name"), ty);
                }
                self.visit_field(node, "body");
                self.cx.leave_block();
                UNKNOWN
            }
            "instanceof_expression" => {
                let left = field(node, "left");
                self.visit_field(node, "left");
                if let Some(right) = field(node, "right") {
                    let ty = self.type_of(right);
                    match field(node, "name") {
                        Some(name) => self.bind(Some(name), ty),
                        None => {
                            if let Some(left) = left {
                                self.cx.narrow_to(left, ty);
                            }
                        }
                    }
                }
                if let Some(pattern) = field(node, "pattern") {
                    self.pattern(pattern);
                }
                EXTERNAL
            }
            "type_pattern" | "record_pattern" => {
                self.pattern(node);
                UNKNOWN
            }
            "cast_expression" => {
                self.visit_field(node, "value");
                field(node, "type").map_or(UNKNOWN, |t| self.type_of(t))
            }
            "parenthesized_expression" => {
                children(node).first().map_or(UNKNOWN, |c| self.visit(*c))
            }
            "ternary_expression" => {
                self.visit_field(node, "condition");
                let yes = self.visit_field(node, "consequence");
                let no = self.visit_field(node, "alternative");
                self.cx.union([yes, no])
            }
            "assignment_expression" => {
                self.visit_field(node, "left");
                self.visit_field(node, "right")
            }
            "array_access" => {
                let array = self.visit_field(node, "array");
                self.visit_field(node, "index");
                self.cx.wrap(array, Ty::Index)
            }
            "array_creation_expression" => {
                let item = field(node, "type").map_or(UNKNOWN, |t| self.type_of(t));
                for child in children(node).into_iter().skip(1) {
                    self.visit(child);
                }
                self.cx.seq(item)
            }
            "class_literal" => {
                self.visit_types(node);
                EXTERNAL
            }
            "labeled_statement" => {
                for child in children(node).into_iter().skip(1) {
                    self.visit(child);
                }
                UNKNOWN
            }
            "break_statement" | "continue_statement" => UNKNOWN,
            "binary_expression" | "unary_expression" | "update_expression" => {
                self.visit_all(node);
                EXTERNAL
            }
            "string_literal" => self.cx.builtin("String"),
            "decimal_integer_literal"
            | "hex_integer_literal"
            | "binary_integer_literal"
            | "octal_integer_literal" => {
                self.cx
                    .builtin(if self.cx.text(node).ends_with(['L', 'l']) {
                        "long"
                    } else {
                        "int"
                    })
            }
            "true" | "false" => self.cx.builtin("boolean"),
            k if k.ends_with("_literal") || matches!(k, "true" | "false") => EXTERNAL,
            k if k.ends_with("_type")
                || matches!(k, "type_identifier" | "scoped_type_identifier") =>
            {
                self.type_of(node)
            }
            _ => {
                self.visit_all(node);
                UNKNOWN
            }
        }
    }

    fn visit_types(&mut self, node: Node<'t>) {
        for child in children(node) {
            self.type_of(child);
        }
    }

    /// `this`, `super` and the like for the innermost class.
    fn own(&mut self, make: impl FnOnce(u32) -> Ty) -> TyId {
        match self.cx.encl.checked_sub(1) {
            Some(class) => self.cx.ty(make(class)),
            None => UNKNOWN,
        }
    }

    fn enclosing_class(&self, name: &str) -> Option<u32> {
        let mut current = self.cx.encl.checked_sub(1);
        while let Some(def) = current {
            let d = &self.cx.defs[def as usize];
            if d.kind.is_type() && self.cx.sym_text(d.name) == name {
                return Some(def);
            }
            current = d.parent;
        }
        None
    }

    /// Resolves `Outer.super` when `Outer` names an enclosing class.
    fn super_qualifier(&mut self, node: Node<'t>, object_node: Node<'t>, object: TyId) -> TyId {
        if child_of(node, "super").is_none() {
            return object;
        }
        let text = self.cx.text(object_node);
        let last = text.rsplit('.').next().unwrap_or(text);
        match self.enclosing_class(last) {
            Some(def) => self.cx.ty(Ty::Super(def)),
            None => object,
        }
    }

    fn import(&mut self, node: Node<'t>) {
        let Some(path) = children(node)
            .into_iter()
            .find(|c| c.kind().ends_with("identifier"))
        else {
            return;
        };
        let is_static = child_of(node, "static").is_some();
        let star = child_of(node, "asterisk").is_some();
        let text: String = self.cx.text(path).split_whitespace().collect();
        let (module, item) = match text.rsplit_once('.') {
            Some((module, item)) if !star => (module, Some(item)),
            _ => (text.as_str(), None),
        };
        let module = self.cx.sym(module);
        let alias = self.cx.sym(item.unwrap_or("*"));
        let what = match item {
            Some(_) => What::Item(alias),
            None => What::All,
        };
        let index = self.cx.imports.len() as u32;
        self.cx.imports.push(Import {
            module,
            // Marks a static import, whose module part names a class.
            level: u8::from(is_static),
            what,
            alias,
            encl: 0,
            local: false,
            reexport: false,
            binds: true,
            line: line_of(node),
        });
        if item.is_some() {
            let ty = self.cx.ty(Ty::Import(index));
            self.cx.refer(alias, ty, RefKind::Import, path, NO_ARGS);
        }
    }

    /// Walks annotations and gives the modifiers that matter.
    fn modifiers(&mut self, node: Node<'t>, def: u32) {
        let Some(modifiers) = child_of(node, "modifiers") else {
            return;
        };
        let mut cursor = modifiers.walk();
        for part in modifiers.children(&mut cursor) {
            match part.kind() {
                "public" | "protected" => self.cx.flag(def, flag::EXPORTED),
                "static" => self.cx.flag(def, flag::STATIC),
                "private" => self.cx.flag(def, flag::PRIVATE),
                "abstract" => self.cx.flag(def, flag::DECL),
                "marker_annotation" | "annotation" => {
                    let name = field(part, "name").map_or("", |n| self.cx.text(n));
                    if matches!(name, "Test" | "ParameterizedTest" | "RepeatedTest") {
                        self.cx.flag(def, flag::TEST);
                    }
                    self.annotation(part);
                }
                _ => {}
            }
        }
        endpoints::java_annotations(self.cx, def, modifiers);
    }

    fn annotation(&mut self, node: Node<'t>) {
        if let Some(name) = field(node, "name").filter(|n| n.kind() == "identifier") {
            self.cx.use_name(name, RefKind::Type, NO_ARGS);
        }
        for argument in field(node, "arguments").map(children).unwrap_or_default() {
            match argument.kind() {
                "element_value_pair" => {
                    self.visit_field(argument, "value");
                }
                _ => {
                    self.visit(argument);
                }
            }
        }
    }

    fn class(&mut self, node: Node<'t>) {
        let Some(name) = field(node, "name") else {
            return;
        };
        let kind = match node.kind() {
            "interface_declaration" | "annotation_type_declaration" => Kind::Interface,
            "enum_declaration" => Kind::Enum,
            _ => Kind::Class,
        };
        let def = self.cx.define(kind, name, node);
        let body = field(node, "body");
        self.sign(def, node, body.map_or(node.end_byte(), |b| b.start_byte()));
        if self.cx.in_function() {
            let sym = self.cx.node_sym(name);
            let ty = self.cx.ty(Ty::Def(def));
            self.cx.declare(sym, ty);
        }
        let (cur, encl) = (self.cx.cur, self.cx.encl);
        self.cx.cur = Some(def);
        self.modifiers(node, def);
        let types = self.type_params.len();
        self.cx.def_mut(def).type_params = self.type_parameters(node);
        let has_super = field(node, "superclass").is_some();
        let mut parents = Vec::new();
        for holder in [
            field(node, "superclass"),
            field(node, "interfaces"),
            child_of(node, "extends_interfaces"),
        ] {
            let mut stack: Vec<Node> = holder.map(children).unwrap_or_default();
            while let Some(part) = stack.pop() {
                if part.kind() == "type_list" {
                    stack.extend(children(part).into_iter().rev());
                } else {
                    parents.push(part);
                }
            }
        }
        let mut super_ty = None;
        for (i, parent) in parents.into_iter().enumerate() {
            let base = self.inherit(parent);
            if has_super && i == 0 {
                super_ty = Some(base);
            }
            self.cx.def_mut(def).bases.push(base);
        }
        let outer_super = std::mem::replace(&mut self.superclass, super_ty);
        self.cx.encl = def + 1;
        for param in field(node, "parameters").map(children).unwrap_or_default() {
            // A record's components are fields with accessors of the same name.
            if let Some(name) = field(param, "name") {
                let item = self.cx.define(Kind::Field, name, param);
                self.cx.flag(item, flag::COMPONENT);
                self.cx.sign(item, param, param.end_byte());
                let ty = field(param, "type").map_or(UNKNOWN, |t| self.type_of(t));
                self.cx.def_mut(item).ty = ty;
            }
        }
        if let Some(body) = body {
            self.visit_all(body);
        }
        self.superclass = outer_super;
        (self.cx.cur, self.cx.encl) = (cur, encl);
        self.type_params.truncate(types);
    }

    /// The signature without the annotations above it.
    fn sign(&mut self, def: u32, node: Node<'t>, end: usize) {
        let mut start = node;
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind() != "modifiers" {
                start = child;
                break;
            }
            let mut inner = child.walk();
            let plain = child
                .children(&mut inner)
                .find(|m| !m.kind().ends_with("annotation"));
            if let Some(plain) = plain {
                start = plain;
                break;
            }
        }
        self.cx.sign(def, start, end);
    }

    fn inherit(&mut self, node: Node<'t>) -> TyId {
        let first = self.cx.refs.len();
        let ty = self.type_of(node);
        if let Some(r) = self.cx.refs.get_mut(first) {
            r.kind = RefKind::Inherit;
        }
        ty
    }

    fn type_parameters(&mut self, node: Node<'t>) -> Vec<TyId> {
        let mut out = Vec::new();
        for param in field(node, "type_parameters")
            .map(children)
            .unwrap_or_default()
        {
            let parts = children(param);
            let Some(name) = parts.iter().find(|p| p.kind().ends_with("identifier")) else {
                continue;
            };
            let sym = self.cx.node_sym(*name);
            self.type_params.push((sym, UNKNOWN));
            let slot = self.type_params.len() - 1;
            let bounds = child_of(param, "type_bound")
                .map(children)
                .unwrap_or_default();
            let bounds: Vec<TyId> = bounds.iter().map(|b| self.type_of(*b)).collect();
            let bound = match self.cx.union(bounds) {
                NOTHING => UNKNOWN,
                bound => bound,
            };
            let ty = self.cx.ty(Ty::Param(sym, bound));
            self.type_params[slot].1 = ty;
            out.push(ty);
        }
        out
    }

    fn method(&mut self, node: Node<'t>) {
        let Some(name) = field(node, "name") else {
            return;
        };
        let def = self.cx.define(Kind::Method, name, node);
        let body = field(node, "body");
        self.sign(def, node, body.map_or(node.end_byte(), |b| b.start_byte()));
        let cur = self.cx.cur.replace(def);
        self.modifiers(node, def);
        if body.is_none() {
            self.cx.flag(def, flag::DECL);
        }
        let types = self.type_params.len();
        let own_types = self.type_parameters(node);
        let ret = field(node, "type").map_or(NOTHING, |t| self.type_of(t));
        self.cx.enter_function();
        let (params, variadic) = self.params(field(node, "parameters"));
        if let Some(throws) = child_of(node, "throws") {
            self.visit_types(throws);
        }
        if let Some(body) = body {
            self.visit(body);
        }
        self.visit_field(node, "value");
        self.cx.leave_function();
        self.cx.cur = cur;
        self.type_params.truncate(types);
        let d = self.cx.def_mut(def);
        d.min_args = (params.len() - usize::from(variadic)).min(254) as u8;
        d.params = params;
        d.type_params = own_types;
        d.ty = ret;
        if variadic {
            d.flags |= flag::VARIADIC;
        }
    }

    fn params(&mut self, list: Option<Node<'t>>) -> (Vec<TyId>, bool) {
        let mut out = Vec::new();
        let mut variadic = false;
        for param in list.map(children).unwrap_or_default() {
            match param.kind() {
                "formal_parameter" => {
                    if let Some(modifiers) = child_of(param, "modifiers") {
                        self.visit_all(modifiers);
                    }
                    let ty = self.declared(param, UNKNOWN);
                    self.bind(field(param, "name"), ty);
                    out.push(ty);
                }
                "spread_parameter" => {
                    let parts = children(param);
                    let ty = parts
                        .iter()
                        .find(|p| !matches!(p.kind(), "modifiers" | "variable_declarator"));
                    let ty = ty.map_or(UNKNOWN, |t| self.type_of(*t));
                    let ty = self.cx.seq(ty);
                    let name = child_of(param, "variable_declarator");
                    self.bind(name.and_then(|n| field(n, "name")), ty);
                    out.push(ty);
                    variadic = true;
                }
                _ => {}
            }
        }
        (out, variadic)
    }

    /// The written type, or `value`'s when it says `var`.
    fn declared(&mut self, node: Node<'t>, value: TyId) -> TyId {
        match field(node, "type") {
            Some(ty) if self.cx.text(ty) == "var" => value,
            Some(ty) => {
                let ty = self.type_of(ty);
                if field(node, "dimensions").is_some() {
                    return self.cx.seq(ty);
                }
                ty
            }
            None => value,
        }
    }

    fn bind(&mut self, name: Option<Node<'t>>, ty: TyId) {
        if let Some(name) = name {
            let sym = self.cx.node_sym(name);
            self.cx.declare(sym, ty);
        }
    }

    fn pattern(&mut self, node: Node<'t>) {
        let parts = children(node);
        if let [ty, name] = parts.as_slice()
            && name.kind() == "identifier"
        {
            let ty = self.type_of(*ty);
            self.bind(Some(*name), ty);
            return;
        }
        for part in parts {
            match part.kind() {
                "identifier" | "type_identifier" => {
                    self.type_of(part);
                }
                _ => self.pattern(part),
            }
        }
    }

    fn fields(&mut self, node: Node<'t>) {
        let declared = self.declared(node, UNKNOWN);
        for item in fields(node, "declarator") {
            let Some(name) = field(item, "name") else {
                continue;
            };
            let def = self.cx.define(Kind::Field, name, node);
            self.sign(def, node, node.end_byte());
            self.cx.def_mut(def).ty = declared;
            let cur = self.cx.cur.replace(def);
            self.modifiers(node, def);
            self.visit_field(item, "value");
            self.cx.cur = cur;
        }
    }

    fn constant(&mut self, node: Node<'t>) {
        let Some(name) = field(node, "name") else {
            return;
        };
        let def = self.cx.define(Kind::Member, name, node);
        let body = field(node, "body");
        self.cx
            .sign(def, name, body.map_or(node.end_byte(), |b| b.start_byte()));
        let enum_ty = self.own(Ty::SelfInst);
        let (cur, encl) = (self.cx.cur.replace(def), self.cx.encl);
        let outer_super = self.superclass.replace(enum_ty);
        if let Some(arguments) = field(node, "arguments") {
            self.visit_all(arguments);
        }
        if let Some(body) = body {
            self.cx.def_mut(def).bases.push(enum_ty);
            let own = self.cx.ty(Ty::SelfInst(def));
            self.cx.def_mut(def).ty = own;
            self.cx.encl = def + 1;
            self.visit_all(body);
        } else {
            self.cx.def_mut(def).ty = enum_ty;
        }
        self.superclass = outer_super;
        (self.cx.cur, self.cx.encl) = (cur, encl);
    }

    fn locals(&mut self, node: Node<'t>) {
        let is_var = field(node, "type").is_some_and(|t| self.cx.text(t) == "var");
        let declared = self.declared(node, UNKNOWN);
        for item in fields(node, "declarator") {
            let value = self.visit_field(item, "value");
            let ty = if is_var { value } else { declared };
            self.bind(field(item, "name"), ty);
        }
    }

    /// What stands before a dot: a value, or the name of a type or package.
    fn scope_of(&mut self, node: Node<'t>) -> TyId {
        if node.kind().ends_with("_type")
            || matches!(node.kind(), "type_identifier" | "scoped_type_identifier")
        {
            let ty = self.type_of(node);
            return match *self.cx.ty_of(ty) {
                Ty::Inst(class) => class,
                _ => ty,
            };
        }
        self.visit(node)
    }

    fn call(&mut self, node: Node<'t>) -> TyId {
        let Some(name) = field(node, "name") else {
            return UNKNOWN;
        };
        let arguments = field(node, "arguments");
        let args = arguments.map(children).unwrap_or_default();
        let count = args.len().min(254) as u8;
        let callee = match field(node, "object") {
            Some(object_node) => {
                let object = self.scope_of(object_node);
                let object = self.super_qualifier(node, object_node, object);
                self.cx.use_attr(object, name, RefKind::Call, count)
            }
            None => {
                // Variables cannot be called, so skip them.
                let sym = self.cx.node_sym(name);
                let encl = self.cx.encl;
                let ty = self.cx.ty(Ty::Name(sym, encl));
                self.cx.refer(sym, ty, RefKind::Call, name, count);
                ty
            }
        };
        let end = self.cx.refs.len();
        let values = self.arguments(&args, callee);
        self.cx.call_ref(end, callee, &values);
        self.cx.call_with(callee, &values)
    }

    fn arguments(&mut self, args: &[Node<'t>], callee: TyId) -> Vec<TyId> {
        let mut values = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            values.push(if arg.kind() == "lambda_expression" {
                let hints: Vec<TyId> = (0..4)
                    .map(|param| {
                        self.cx.wrap(callee, |callee| Ty::ArgOf {
                            callee,
                            arg: i.min(254) as u8,
                            param,
                        })
                    })
                    .collect();
                self.lambda(*arg, &hints)
            } else {
                self.visit(*arg)
            });
        }
        values
    }

    fn lambda(&mut self, node: Node<'t>, hints: &[TyId]) -> TyId {
        self.cx.enter_function();
        let mut params = Vec::new();
        if let Some(list) = field(node, "parameters") {
            match list.kind() {
                "formal_parameters" => params = self.params(Some(list)).0,
                _ => {
                    let names = match list.kind() {
                        "identifier" => vec![list],
                        _ => children(list),
                    };
                    for (i, name) in names.into_iter().enumerate() {
                        let ty = hints.get(i).copied().unwrap_or(UNKNOWN);
                        self.bind(Some(name), ty);
                        params.push(ty);
                    }
                }
            }
        }
        let value = self.visit_field(node, "body");
        self.cx.leave_function();
        self.cx.ty(Ty::Fn(params.into(), value))
    }

    fn creation(&mut self, node: Node<'t>) -> TyId {
        let args = field(node, "arguments").map(children).unwrap_or_default();
        let outer = node
            .child(0)
            .filter(|n| n.is_named())
            .map(|n| self.visit(n));
        let first = self.cx.refs.len();
        let ty = field(node, "type").map_or(UNKNOWN, |t| {
            if let Some(object) = outer {
                let class = self.cx.use_attr(object, t, RefKind::Type, NO_ARGS);
                self.cx.wrap(class, Ty::Inst)
            } else {
                self.type_of(t)
            }
        });
        if let Some(r) = self.cx.refs.get_mut(first) {
            r.kind = RefKind::Call;
        }
        let values: Vec<_> = args.iter().map(|a| self.visit(*a)).collect();
        self.cx
            .constructor(ty, node, &values, args.len().min(254) as u8);
        if let Some(body) = child_of(node, "class_body") {
            self.anonymous(node, body, ty);
        }
        ty
    }

    /// `new Foo() { ... }` is a class of its own below Foo.
    fn anonymous(&mut self, node: Node<'t>, body: Node<'t>, base: TyId) {
        let sym = self.cx.sym("<anonymous>");
        let def = self.cx.define_as(Kind::Class, sym, node, node);
        self.cx.sign(def, node, body.start_byte());
        self.cx.def_mut(def).bases.push(base);
        let (cur, encl) = (self.cx.cur.replace(def), self.cx.encl);
        let outer_super = self.superclass.replace(base);
        self.cx.encl = def + 1;
        self.visit_all(body);
        self.superclass = outer_super;
        (self.cx.cur, self.cx.encl) = (cur, encl);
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
                let sym = self.cx.node_sym(node);
                if let Some((_, ty)) = self.type_params.iter().rev().find(|(s, _)| *s == sym) {
                    return *ty;
                }
                let class = self.cx.use_name(node, RefKind::Type, NO_ARGS);
                self.cx.wrap(class, Ty::Inst)
            }
            "scoped_type_identifier" | "scoped_identifier" => {
                let parts: Vec<Node> = children(node)
                    .into_iter()
                    .filter(|c| !c.kind().ends_with("annotation"))
                    .collect();
                let (Some(outer), Some(name)) = (parts.first(), parts.last()) else {
                    return UNKNOWN;
                };
                let outer = self.scope_of(*outer);
                let class = self.cx.use_attr(outer, *name, RefKind::Type, NO_ARGS);
                self.cx.wrap(class, Ty::Inst)
            }
            "generic_type" => {
                let parts = children(node);
                let head = parts.first().copied();
                let base = head.map_or(UNKNOWN, |h| self.type_of(h));
                let args = child_of(node, "type_arguments")
                    .map(children)
                    .unwrap_or_default();
                let args: Vec<TyId> = args.iter().map(|a| self.type_of(*a)).collect();
                let name = head.map_or("", |h| self.cx.text(h));
                let first = args.first().copied().unwrap_or(UNKNOWN);
                match name.rsplit('.').next().unwrap_or(name) {
                    n if SEQUENCES.contains(&n) => self.cx.seq(first),
                    n if MAPS.contains(&n) => {
                        let value = args.get(1).copied().unwrap_or(UNKNOWN);
                        self.cx.ty(Ty::Map(first, value))
                    }
                    // `Class<Foo>` holds Foo itself.
                    "Class" => match *self.cx.ty_of(first) {
                        Ty::Inst(class) => class,
                        _ => UNKNOWN,
                    },
                    _ => self.cx.wrap(base, |b| Ty::Applied(b, args.into())),
                }
            }
            "array_type" => {
                let item = field(node, "element").map_or(UNKNOWN, |e| self.type_of(e));
                self.cx.seq(item)
            }
            "wildcard" | "annotated_type" => {
                children(node).last().map_or(UNKNOWN, |c| self.type_of(*c))
            }
            "integral_type" | "floating_point_type" | "boolean_type" => {
                self.cx.builtin(self.cx.text(node))
            }
            "void_type" => NOTHING,
            "marker_annotation" | "annotation" => {
                self.annotation(node);
                UNKNOWN
            }
            _ => {
                self.visit_types(node);
                UNKNOWN
            }
        }
    }
}
