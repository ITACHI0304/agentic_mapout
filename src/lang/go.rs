//! Go extraction.

use super::*;

pub fn walk(cx: &mut Cx, root: Node) {
    let mut w = Walker {
        cx,
        type_params: Vec::new(),
        fields_of: None,
    };
    for child in children(root) {
        w.top(child);
    }
}

struct Walker<'c, 's> {
    cx: &'c mut Cx<'s>,
    type_params: Vec<(Sym, TyId)>,
    /// Definition that the next struct or interface type describes.
    fields_of: Option<u32>,
}

fn is_exported(name: &str) -> bool {
    name.starts_with(char::is_uppercase)
}

/// Whether build constraints before `package` exclude this file from normal builds.
fn is_build_ignored(head: &str) -> bool {
    head.lines().any(|line| {
        let line = line.trim();
        line.strip_prefix("//go:build")
            .or_else(|| line.strip_prefix("// +build"))
            .is_some_and(|rest| rest.split_whitespace().eq(["ignore"]))
    })
}

impl<'t> Walker<'_, '_> {
    fn top(&mut self, node: Node<'t>) {
        match node.kind() {
            "package_clause" => {
                let head = self.cx.src.get(..node.start_byte()).unwrap_or("");
                if !is_build_ignored(head)
                    && let Some(name) = children(node).first()
                {
                    self.cx.package = self.cx.text(*name).to_string();
                }
            }
            "import_declaration" => {
                let mut stack = children(node);
                while let Some(spec) = stack.pop() {
                    if spec.kind() == "import_spec" {
                        self.import(spec);
                    } else {
                        stack.extend(children(spec));
                    }
                }
            }
            "function_declaration" | "method_declaration" => self.function(node),
            _ => {
                self.visit(node);
            }
        }
    }

    fn import(&mut self, spec: Node<'t>) {
        let Some(path) = field(spec, "path") else {
            return;
        };
        let text = self.cx.text(path).trim_matches(['"', '`']).to_string();
        let module = self.cx.sym(&text);
        let name = field(spec, "name").map(|n| self.cx.text(n).to_string());
        let (what, alias) = match name.as_deref() {
            Some("_") => return,
            Some(".") => (What::All, "*".to_string()),
            Some(name) => (What::Module, name.to_string()),
            // An unaliased import binds the package's declared name.
            None => (What::Module, String::new()),
        };
        let alias = self.cx.sym(&alias);
        self.cx.imports.push(Import {
            module,
            level: 0,
            what,
            alias,
            encl: 0,
            local: false,
            reexport: false,
            binds: true,
            line: line_of(spec),
        });
    }

    fn function(&mut self, node: Node<'t>) {
        let Some(name) = field(node, "name") else {
            return;
        };
        let receiver = field(node, "receiver").and_then(|r| children(r).first().copied());
        let kind = match receiver {
            Some(_) => Kind::Method,
            None => Kind::Function,
        };
        let def = self.cx.define(kind, name, node);
        let end = field(node, "body").map_or(node.end_byte(), |b| b.start_byte());
        self.cx.sign(def, node, end);
        let text = self.cx.text(name);
        if is_exported(text) {
            self.cx.flag(def, flag::EXPORTED);
        }
        if self.cx.test_file
            && !["Test", "Benchmark", "Fuzz", "Example"]
                .iter()
                .any(|p| text.starts_with(p))
        {
            self.cx.def_mut(def).flags |= flag::TEST;
        }
        let types = self.type_params.len();
        self.type_parameters(node);
        self.cx.def_mut(def).type_params = self.type_params[types..].iter().map(|p| p.1).collect();
        self.cx.enter_function();
        let cur = self.cx.cur.replace(def);
        if let Some(receiver) = receiver
            && let Some(ty) = field(receiver, "type")
        {
            self.receiver_types(ty);
            let ty = self.type_of(ty);
            self.cx.def_mut(def).owner = Some(match *self.cx.ty_of(ty) {
                Ty::Inst(class) => class,
                _ => ty,
            });
            if let Some(name) = field(receiver, "name") {
                let sym = self.cx.node_sym(name);
                self.cx.declare(sym, ty);
            }
        }
        let (params, variadic) = self.params(field(node, "parameters"));
        let ret = self.result(node);
        if let Some(body) = field(node, "body") {
            self.visit(body);
        }
        self.cx.cur = cur;
        self.cx.leave_function();
        self.type_params.truncate(types);
        let d = self.cx.def_mut(def);
        d.params = params;
        d.ty = ret;
        if variadic {
            d.flags |= flag::VARIADIC;
        }
    }

    /// `func (l *List[T])` brings T into scope.
    fn receiver_types(&mut self, ty: Node<'t>) {
        let mut node = ty;
        while matches!(node.kind(), "pointer_type" | "parenthesized_type") {
            match children(node).first() {
                Some(inner) => node = *inner,
                None => return,
            }
        }
        if let Some(args) = field(node, "type_arguments") {
            for arg in children(args) {
                let sym = self.cx.node_sym(arg);
                let ty = self.cx.ty(Ty::Param(sym, UNKNOWN));
                self.type_params.push((sym, ty));
            }
        }
    }

    fn type_parameters(&mut self, node: Node<'t>) {
        for param in field(node, "type_parameters")
            .map(children)
            .unwrap_or_default()
        {
            let bound = field(param, "type").map_or(UNKNOWN, |t| {
                children(t).first().map_or(UNKNOWN, |t| self.type_of(*t))
            });
            for name in fields(param, "name") {
                let sym = self.cx.node_sym(name);
                let ty = self.cx.ty(Ty::Param(sym, bound));
                self.type_params.push((sym, ty));
            }
        }
    }

    fn params(&mut self, list: Option<Node<'t>>) -> (Vec<TyId>, bool) {
        let mut out = Vec::new();
        let mut variadic = false;
        for param in list.map(children).unwrap_or_default() {
            let mut ty = field(param, "type").map_or(UNKNOWN, |t| self.type_of(t));
            if param.kind() == "variadic_parameter_declaration" {
                ty = self.cx.seq(ty);
                variadic = true;
            }
            let names = fields(param, "name");
            out.extend(std::iter::repeat_n(ty, names.len().max(1)));
            for name in names {
                let sym = self.cx.node_sym(name);
                self.cx.declare(sym, ty);
            }
        }
        (out, variadic)
    }

    fn result(&mut self, node: Node<'t>) -> TyId {
        let Some(result) = field(node, "result") else {
            return NOTHING;
        };
        if result.kind() != "parameter_list" {
            return self.type_of(result);
        }
        let (types, _) = self.params(Some(result));
        match types.as_slice() {
            [one] => *one,
            _ => self.cx.ty(Ty::Tuple(types.into())),
        }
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
            "identifier" => match self.cx.text(node) {
                "nil" => NOTHING,
                "_" | "true" | "false" | "iota" => EXTERNAL,
                _ => self.cx.use_name(node, kind, args),
            },
            "selector_expression" => {
                let object = self.visit_field(node, "operand");
                match field(node, "field") {
                    Some(name) => self.cx.use_attr(object, name, kind, args),
                    None => UNKNOWN,
                }
            }
            "call_expression" => self.call(node),
            "composite_literal" => self.composite(node),
            "func_literal" => {
                self.cx.enter_function();
                let (params, _) = self.params(field(node, "parameters"));
                let ret = self.result(node);
                self.visit_field(node, "body");
                self.cx.leave_function();
                self.cx.ty(Ty::Fn(params.into(), ret))
            }
            "type_assertion_expression" => {
                self.visit_field(node, "operand");
                field(node, "type").map_or(UNKNOWN, |t| self.type_of(t))
            }
            "type_conversion_expression" => {
                let arg = self.visit_field(node, "operand");
                // The grammar treats f[T](x) as a conversion.
                if let Some(t) = field(node, "type").filter(|t| t.kind() == "generic_type") {
                    let callee =
                        field(t, "type").map_or(UNKNOWN, |f| self.visit_as(f, RefKind::Call, 1));
                    let applied = self.applied(t, callee);
                    return self.cx.call(applied, &[arg]);
                }
                field(node, "type").map_or(UNKNOWN, |t| self.type_of(t))
            }
            "unary_expression" => {
                let ty = self.visit_field(node, "operand");
                match field(node, "operator").map_or("", |o| self.cx.text(o)) {
                    "&" | "*" => ty,
                    "<-" => self.cx.wrap(ty, Ty::Elem),
                    _ => EXTERNAL,
                }
            }
            "parenthesized_expression" => {
                children(node).first().map_or(UNKNOWN, |c| self.visit(*c))
            }
            "index_expression" => {
                let ty = self.visit_field(node, "operand");
                self.visit_field(node, "index");
                self.cx.wrap(ty, Ty::Index)
            }
            "slice_expression" => {
                let ty = self.visit_field(node, "operand");
                for name in ["start", "end", "capacity"] {
                    self.visit_field(node, name);
                }
                ty
            }
            "binary_expression" => {
                self.visit_all(node);
                EXTERNAL
            }
            "short_var_declaration" => {
                self.assign(node, true);
                UNKNOWN
            }
            "assignment_statement" => {
                self.assign(node, false);
                UNKNOWN
            }
            "var_spec" | "const_spec" => {
                self.variables(node);
                UNKNOWN
            }
            "type_spec" | "type_alias" => {
                self.type_spec(node);
                UNKNOWN
            }
            "block" | "expression_case" | "default_case" | "communication_case" => {
                self.cx.enter_block();
                self.visit_all(node);
                self.cx.leave_block();
                UNKNOWN
            }
            "if_statement" | "expression_switch_statement" | "for_statement" => {
                self.cx.enter_block();
                self.visit_all(node);
                self.cx.leave_block();
                UNKNOWN
            }
            "range_clause" => {
                let source = self.visit_field(node, "right");
                let item = self.cx.wrap(source, Ty::Elem);
                let value = self.cx.wrap(source, Ty::Index);
                let left = field(node, "left").map(children).unwrap_or_default();
                let declares = child_of(node, ":=").is_some();
                for (i, target) in left.into_iter().enumerate() {
                    // The first of two is a position or key.
                    let ty = match i {
                        0 => match self.cx.ty_of(source) {
                            Ty::Map(key, _) => *key,
                            _ => item,
                        },
                        _ => value,
                    };
                    self.store(target, ty, declares);
                }
                UNKNOWN
            }
            "type_switch_statement" => {
                self.type_switch(node);
                UNKNOWN
            }
            "labeled_statement" => {
                for child in children(node).into_iter().skip(1) {
                    self.visit(child);
                }
                UNKNOWN
            }
            "break_statement" | "continue_statement" | "goto_statement" => UNKNOWN,
            "int_literal"
            | "float_literal"
            | "rune_literal"
            | "imaginary_literal"
            | "nil"
            | "true"
            | "false"
            | "interpreted_string_literal"
            | "raw_string_literal"
            | "iota" => EXTERNAL,
            k if k.ends_with("_type") || k == "type_identifier" => {
                let ty = self.type_of(node);
                match *self.cx.ty_of(ty) {
                    Ty::Inst(class) => class,
                    _ => ty,
                }
            }
            _ => {
                self.visit_all(node);
                UNKNOWN
            }
        }
    }

    fn applied(&mut self, node: Node<'t>, callee: TyId) -> TyId {
        let Some(types) = field(node, "type_arguments") else {
            return callee;
        };
        let args = children(types)
            .into_iter()
            .map(|t| self.type_of(t))
            .collect();
        self.cx.wrap(callee, |c| Ty::Applied(c, args))
    }

    fn call(&mut self, node: Node<'t>) -> TyId {
        let Some(function) = field(node, "function") else {
            return UNKNOWN;
        };
        let args = field(node, "arguments").map(children).unwrap_or_default();
        let count = args.len().min(254) as u8;
        let callee = if function.kind() == "index_expression"
            && let Some(base) = field(function, "operand")
            && let Some(index) = field(function, "index")
        {
            // The grammar also parses f[T]() as an indexed callee.
            let base = self.visit_as(base, RefKind::Call, count);
            let ty = self.type_of(index);
            // Index preserves functions and selects the item of a slice or map.
            let indexed = self.cx.wrap(base, Ty::Index);
            self.cx.wrap(indexed, |c| Ty::Applied(c, Box::new([ty])))
        } else {
            self.visit_as(function, RefKind::Call, count)
        };
        let values: Vec<TyId> = args.iter().map(|a| self.visit(*a)).collect();
        endpoints::go_call(self.cx, node, callee, &args);
        let callee = self.applied(node, callee);
        self.cx.call(callee, &values)
    }

    fn composite(&mut self, node: Node<'t>) -> TyId {
        let ty = field(node, "type").map_or(UNKNOWN, |t| self.type_of(t));
        if let Some(body) = field(node, "body") {
            self.literal_value(body, ty);
        }
        ty
    }

    fn literal_value(&mut self, body: Node<'t>, ty: TyId) {
        let item = match *self.cx.ty_of(ty) {
            Ty::Seq(item) | Ty::Map(_, item) => Some(item),
            _ => None,
        };
        for element in children(body) {
            let parts = match element.kind() {
                "keyed_element" => children(element),
                _ => vec![element],
            };
            let (key, value) = match parts.as_slice() {
                [key, value] => (Some(*key), *value),
                [value] => (None, *value),
                _ => continue,
            };
            if let Some(key) = key {
                let inner = children(key).first().copied().unwrap_or(key);
                if item.is_none() && inner.kind() == "identifier" {
                    let sym = self.cx.node_sym(inner);
                    if self.cx.local(sym).is_some() {
                        self.cx.use_attr(ty, inner, RefKind::Value, NO_ARGS);
                    } else {
                        let target = self.cx.wrap(ty, |t| Ty::Part(t, sym));
                        if target != UNKNOWN {
                            self.cx.refer(sym, target, RefKind::Value, inner, NO_ARGS);
                        } else {
                            self.visit(key);
                        }
                    }
                } else {
                    self.visit(key);
                }
            }
            // `[]Foo{{Bar: 1}}` leaves the inner type out.
            let inner = children(value).first().copied().unwrap_or(value);
            if inner.kind() == "literal_value" {
                self.literal_value(inner, item.unwrap_or(UNKNOWN));
            } else {
                self.visit(value);
            }
        }
    }

    fn assign(&mut self, node: Node<'t>, declares: bool) {
        let right = field(node, "right").map(children).unwrap_or_default();
        let left = field(node, "left").map(children).unwrap_or_default();
        let values: Vec<TyId> = right.iter().map(|r| self.visit(*r)).collect();
        for (i, target) in left.iter().enumerate() {
            let ty = match values.as_slice() {
                [only] if left.len() > 1 => self.cx.wrap(*only, |t| Ty::Nth(t, i.min(255) as u8)),
                _ => values.get(i).copied().unwrap_or(UNKNOWN),
            };
            self.store(*target, ty, declares);
        }
    }

    fn store(&mut self, target: Node<'t>, ty: TyId, declares: bool) {
        if target.kind() == "identifier" {
            if self.cx.text(target) == "_" {
                return;
            }
            let sym = self.cx.node_sym(target);
            if declares {
                self.cx.declare(sym, ty);
                return;
            }
            if self.cx.local(sym).is_some() {
                // A variable keeps the type it was declared with.
                return;
            }
        }
        self.visit(target);
    }

    fn variables(&mut self, node: Node<'t>) {
        let kind = match node.kind() {
            "const_spec" => Kind::Const,
            _ => Kind::Var,
        };
        let declared = field(node, "type").map(|t| self.type_of(t));
        let values: Vec<TyId> = field(node, "value")
            .map(children)
            .unwrap_or_default()
            .iter()
            .map(|v| self.visit(*v))
            .collect();
        let names = fields(node, "name");
        let names: Vec<Node> = names
            .into_iter()
            .filter(|n| n.kind() == "identifier")
            .collect();
        for (i, name) in names.iter().enumerate() {
            let value = match values.as_slice() {
                [only] if names.len() > 1 => self.cx.wrap(*only, |t| Ty::Nth(t, i.min(255) as u8)),
                _ => values.get(i).copied().unwrap_or(EXTERNAL),
            };
            let ty = declared.unwrap_or(value);
            if self.cx.at_top() {
                let def = self.cx.define(kind, *name, node);
                self.cx.sign(def, node, node.end_byte());
                self.cx.def_mut(def).ty = ty;
                if is_exported(self.cx.text(*name)) {
                    self.cx.flag(def, flag::EXPORTED);
                }
            } else {
                let sym = self.cx.node_sym(*name);
                self.cx.declare(sym, ty);
            }
        }
    }

    fn type_spec(&mut self, node: Node<'t>) {
        let (Some(name), Some(ty)) = (field(node, "name"), field(node, "type")) else {
            return;
        };
        let kind = match ty.kind() {
            "struct_type" => Kind::Struct,
            "interface_type" => Kind::Interface,
            _ if node.kind() == "type_alias" => Kind::Type,
            // `type Names []string` is a type of its own that can have methods.
            _ => Kind::Class,
        };
        let def = self.cx.define(kind, name, node);
        let end = match kind {
            Kind::Struct | Kind::Interface => ty.start_byte() + ty.kind().len() - "_type".len(),
            _ => node.end_byte(),
        };
        self.cx.sign(def, node, end);
        if is_exported(self.cx.text(name)) {
            self.cx.flag(def, flag::EXPORTED);
        }
        if !self.cx.at_top() {
            let sym = self.cx.node_sym(name);
            let ty = self.cx.ty(Ty::Def(def));
            self.cx.declare(sym, ty);
        }
        let types = self.type_params.len();
        self.type_parameters(node);
        self.cx.def_mut(def).type_params = self.type_params[types..].iter().map(|p| p.1).collect();
        let cur = self.cx.cur.replace(def);
        self.fields_of = Some(def);
        let target = self.type_of(ty);
        self.fields_of = None;
        self.cx.cur = cur;
        self.type_params.truncate(types);
        self.cx.def_mut(def).ty = target;
    }

    fn type_switch(&mut self, node: Node<'t>) {
        self.cx.enter_block();
        self.visit_field(node, "initializer");
        let value = self.visit_field(node, "value");
        let alias = field(node, "alias").and_then(|a| children(a).first().copied());
        let alias = alias.map(|a| self.cx.node_sym(a));
        for case in children(node) {
            if !matches!(case.kind(), "type_case" | "default_case") {
                continue;
            }
            let types = fields(case, "type");
            let parts: Vec<TyId> = types.iter().map(|t| self.type_of(*t)).collect();
            self.cx.enter_block();
            if let Some(alias) = alias {
                let ty = match parts.as_slice() {
                    [one] => *one,
                    _ => value,
                };
                self.cx.declare(alias, ty);
            }
            for child in children(case) {
                if !types.contains(&child) {
                    self.visit(child);
                }
            }
            self.cx.leave_block();
        }
        self.cx.leave_block();
    }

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
        let owner = self.fields_of.take();
        match node.kind() {
            "type_identifier" | "identifier" => {
                let sym = self.cx.node_sym(node);
                if let Some((_, ty)) = self.type_params.iter().rev().find(|(s, _)| *s == sym) {
                    return *ty;
                }
                if self.cx.text(node) == "any" {
                    return UNKNOWN;
                }
                let class = self.cx.use_name(node, RefKind::Type, NO_ARGS);
                self.cx.wrap(class, Ty::Inst)
            }
            "qualified_type" | "selector_expression" => {
                let package = field(node, "package").or(field(node, "operand"));
                let object = package.map_or(UNKNOWN, |p| {
                    let sym = self.cx.node_sym(p);
                    self.cx.name_ty(sym)
                });
                let Some(name) = field(node, "name").or(field(node, "field")) else {
                    return UNKNOWN;
                };
                let class = self.cx.use_attr(object, name, RefKind::Type, NO_ARGS);
                self.cx.wrap(class, Ty::Inst)
            }
            "pointer_type" | "parenthesized_type" | "type_elem" | "negated_type" => {
                children(node).first().map_or(UNKNOWN, |c| self.type_of(*c))
            }
            "unary_expression" => field(node, "operand").map_or(UNKNOWN, |c| self.type_of(c)),
            "slice_type" | "array_type" | "implicit_length_array_type" => {
                if let Some(length) = field(node, "length") {
                    self.visit(length);
                }
                let item = field(node, "element").map_or(UNKNOWN, |e| self.type_of(e));
                self.cx.seq(item)
            }
            "map_type" => {
                let key = field(node, "key").map_or(UNKNOWN, |k| self.type_of(k));
                let value = field(node, "value").map_or(UNKNOWN, |v| self.type_of(v));
                self.cx.ty(Ty::Map(key, value))
            }
            "channel_type" => {
                let item = field(node, "value").map_or(UNKNOWN, |v| self.type_of(v));
                self.cx.seq(item)
            }
            "generic_type" => {
                let ty = field(node, "type").map_or(UNKNOWN, |t| self.type_of(t));
                let args: Vec<TyId> = field(node, "type_arguments")
                    .map(children)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|arg| self.type_of(arg))
                    .collect();
                if args.is_empty() {
                    ty
                } else {
                    self.cx.wrap(ty, |b| Ty::Applied(b, args.into()))
                }
            }
            "function_type" => {
                self.cx.enter_function();
                let (params, _) = self.params(field(node, "parameters"));
                let ret = self.result(node);
                self.cx.leave_function();
                self.cx.ty(Ty::Fn(params.into(), ret))
            }
            "struct_type" => {
                for list in children(node) {
                    for item in children(list) {
                        self.struct_field(item, owner);
                    }
                }
                self.own_type(owner)
            }
            "interface_type" => {
                for item in children(node) {
                    self.interface_item(item, owner);
                }
                self.own_type(owner)
            }
            _ => {
                for child in children(node) {
                    self.type_of(child);
                }
                UNKNOWN
            }
        }
    }

    fn own_type(&mut self, owner: Option<u32>) -> TyId {
        match owner {
            Some(def) => self.cx.ty(Ty::SelfInst(def)),
            None => UNKNOWN,
        }
    }

    fn struct_field(&mut self, item: Node<'t>, owner: Option<u32>) {
        let names = fields(item, "name");
        let ty_node = field(item, "type");
        let first = self.cx.refs.len();
        let ty = ty_node.map_or(UNKNOWN, |t| self.type_of(t));
        let Some(owner) = owner else {
            return;
        };
        if names.is_empty() {
            // An embedded type lends its members.
            if let Some(r) = self.cx.refs.get_mut(first) {
                r.kind = RefKind::Inherit;
            }
            self.cx.def_mut(owner).bases.push(ty);
        }
        let embedded = ty_node.filter(|_| names.is_empty()).map(|t| {
            let name = field(t, "name").or(field(t, "type"));
            name.unwrap_or(t)
        });
        for name in names.into_iter().chain(embedded) {
            let def = self.cx.define(Kind::Field, name, item);
            self.cx.sign(def, item, item.end_byte());
            self.cx.def_mut(def).parent = Some(owner);
            self.cx.def_mut(def).ty = ty;
            if is_exported(self.cx.text(name)) {
                self.cx.flag(def, flag::EXPORTED);
            }
        }
    }

    fn interface_item(&mut self, item: Node<'t>, owner: Option<u32>) {
        if item.kind() != "method_elem" {
            let ty = self.type_of(item);
            if let (Some(owner), 1) = (owner, children(item).len()) {
                self.cx.def_mut(owner).bases.push(ty);
            }
            return;
        }
        self.cx.enter_function();
        let (params, _) = self.params(field(item, "parameters"));
        let ret = self.result(item);
        self.cx.leave_function();
        if let (Some(owner), Some(name)) = (owner, field(item, "name")) {
            let def = self.cx.define(Kind::Method, name, item);
            self.cx.sign(def, item, item.end_byte());
            let d = self.cx.def_mut(def);
            d.parent = Some(owner);
            d.params = params;
            d.ty = ret;
            d.flags |= flag::DECL | flag::EXPORTED;
        }
    }
}
