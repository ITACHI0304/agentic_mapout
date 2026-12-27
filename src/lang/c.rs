//! C and C++ extraction.

use super::*;
use std::borrow::Cow;

/// Whether a `.h` file only makes sense as C++.
pub fn looks_like_cpp(text: &str) -> bool {
    text.lines().take(2000).any(|line| {
        let line = line.trim_start();
        line.starts_with("namespace ")
            || line.starts_with("template <")
            || line.starts_with("template<")
            || line.starts_with("using ")
            || line.starts_with("class ")
            || line.starts_with("enum class ")
            || line.starts_with("virtual ")
            || line.starts_with("friend class ")
            || matches!(line.trim_end(), "public:" | "private:" | "protected:")
    })
}

/// Blanks out `#ifdef __cplusplus` blocks that only open or close
/// `extern "C" {`: their lone brace would hide the rest of the file.
pub fn without_linkage(text: &str) -> Cow<'_, str> {
    if !text.contains("__cplusplus") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut block = String::new();
    for line in text.split_inclusive('\n') {
        let directive = line.trim_start();
        let opens = directive.starts_with("#if") && directive.contains("__cplusplus");
        if block.is_empty() && !opens {
            out.push_str(line);
            continue;
        }
        block.push_str(line);
        if !directive.starts_with("#endif") && block.len() < 400 {
            continue;
        }
        let (open, close) = (block.matches('{').count(), block.matches('}').count());
        if open != close && directive.starts_with("#endif") {
            let blank = |c: char| {
                if c == '\n' {
                    "\n"
                } else {
                    &"    "[..c.len_utf8()]
                }
            };
            out.extend(block.chars().map(blank));
        } else {
            out.push_str(&block);
        }
        block.clear();
    }
    out.push_str(&block);
    Cow::Owned(out)
}

fn macro_word(word: &str) -> bool {
    word.len() >= 2
        && word.bytes().any(|c| c.is_ascii_uppercase())
        && word
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
}

fn c_keyword(word: &str) -> bool {
    matches!(
        word,
        "const"
            | "volatile"
            | "static"
            | "virtual"
            | "inline"
            | "constexpr"
            | "consteval"
            | "constinit"
            | "explicit"
            | "extern"
            | "friend"
            | "mutable"
            | "register"
            | "thread_local"
            | "unsigned"
            | "signed"
            | "long"
            | "short"
            | "int"
            | "char"
            | "void"
            | "bool"
            | "float"
            | "double"
            | "auto"
            | "struct"
            | "class"
            | "enum"
            | "union"
            | "typename"
            | "typedef"
            | "using"
            | "restrict"
            | "noexcept"
            | "override"
            | "final"
            | "return"
            | "throw"
            | "new"
            | "delete"
            | "case"
            | "co_return"
            | "co_await"
            | "co_yield"
            | "operator"
            | "public"
            | "private"
            | "protected"
            | "if"
            | "for"
            | "while"
            | "switch"
            | "do"
            | "else"
            | "try"
            | "catch"
            | "sizeof"
            | "alignof"
            | "decltype"
            | "namespace"
            | "template"
    )
}

struct Token<'a> {
    word: &'a str,
    start: usize,
    after: usize,
}

/// Keep delimiters paired so skipping even nested annotation arguments takes
/// constant time. Comments, preprocessing lines and literals are opaque.
fn tokens(text: &str) -> Vec<Token<'_>> {
    let b = text.as_bytes();
    let mut out: Vec<Token> = Vec::new();
    let mut opens = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        i += 1;
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'#' || b[start..].starts_with(b"//") {
            while i < b.len() && (b[i] != b'\n' || b[i - 1] == b'\\') {
                i += 1;
            }
            continue;
        }
        if b[start..].starts_with(b"/*") {
            i += 1;
            while i < b.len() && !b[i..].starts_with(b"*/") {
                i += 1;
            }
            i += 2;
            continue;
        }
        if matches!(c, b'"' | b'\'') {
            while i < b.len() {
                let d = b[i];
                i += 1;
                if d == c || d == b'\n' {
                    break;
                }
                if d == b'\\' && i < b.len() {
                    i += 1;
                }
            }
        } else if c.is_ascii_alphanumeric() || c == b'_' || !c.is_ascii() {
            while b
                .get(i)
                .is_some_and(|d| d.is_ascii_alphanumeric() || *d == b'_' || !d.is_ascii())
            {
                i += 1;
            }
            if matches!(&text[start..i], "R" | "u8R" | "LR" | "uR" | "UR")
                && b.get(i) == Some(&b'"')
                && let Some(n) = b[i + 1..].iter().take(17).position(|c| *c == b'(')
            {
                let delimiter = &b[i + 1..i + 1 + n];
                i += n + 2;
                while i < b.len() {
                    i += 1;
                    if b[i - 1] == b')'
                        && b[i..].starts_with(delimiter)
                        && b.get(i + n) == Some(&b'"')
                    {
                        i += n + 1;
                        break;
                    }
                }
            }
        }
        let index = out.len();
        let mut after = index + 1;
        match c {
            b'(' | b'[' => opens.push(index),
            b')' | b']' => {
                if let Some(open) = opens.pop() {
                    out[open].after = index + 1;
                    after = open;
                }
            }
            _ => {}
        }
        out.push(Token {
            word: &text[start..i],
            start,
            after,
        });
    }
    out
}

/// Mask decoration only in declaration positions. The walker still reads
/// the original text at the parser's byte offsets.
pub fn prepared(text: &str, header: bool) -> (Cow<'_, str>, bool) {
    let words = tokens(text);
    let word = |i: usize| words.get(i).map_or("", |t| t.word);
    let ident = |s: &str| s.starts_with(|c: char| c == '_' || c.is_alphabetic());
    let mut out = None;
    let mut record = false;
    let mut braces = Vec::new();
    let mut cpp = false;
    let mut i = 0;
    while i < words.len() {
        let t = &words[i];
        let prev = word(i.wrapping_sub(1));
        let before = word(i.wrapping_sub(2));
        let next = word(i + 1);
        let mut end = i;
        let mut skip_name = false;
        match t.word {
            "class" | "struct" | "union" => {
                cpp |= t.word == "class";
                // Leave the final identifier and any contextual 'final' intact.
                let mut j = i + 1;
                for _ in 0..12 {
                    if word(j) == "[" && word(j + 1) == "[" {
                        j = words[j].after;
                    } else if (macro_word(word(j))
                        || matches!(word(j), "alignas" | "__attribute__" | "__declspec"))
                        && word(j + 1) == "("
                    {
                        j = words[j + 1].after;
                    } else if ident(word(j)) && !c_keyword(word(j)) {
                        let tail = j + 1 + usize::from(word(j + 1) == "final");
                        if matches!(word(tail), "{" | ":") {
                            record = true;
                            cpp |= word(tail) == ":" || tail > j + 1;
                            if j > i + 1 {
                                i += 1;
                                end = j;
                                skip_name = true;
                            }
                            break;
                        }
                        if matches!(word(j + 1), "<" | ":") {
                            record = true;
                        }
                        if !macro_word(word(j)) {
                            break;
                        }
                        j += 1;
                    } else {
                        if word(j) == "{" {
                            record = true;
                        }
                        break;
                    }
                }
            }
            "{" => {
                braces.push(record);
                record = false;
            }
            "}" => {
                braces.pop();
                record = false;
            }
            ";" => record = false,
            "(" if header
                && braces.last() == Some(&true)
                && ident(prev)
                && matches!(word(t.after), ";" | "{" | "const" | "override" | "=") =>
            {
                cpp = true
            }
            w if macro_word(w) => {
                let mut after = if next == "(" {
                    words[i + 1].after
                } else {
                    i + 1
                };
                let mut k = i;
                for _ in 0..8 {
                    let p = word(k.wrapping_sub(1));
                    if matches!(
                        p,
                        "const" | "volatile" | "noexcept" | "override" | "final" | "&"
                    ) {
                        k -= 1;
                    } else if p == ")" {
                        let open = words[k - 1].after;
                        if open < k - 1 {
                            let head = word(open.wrapping_sub(1));
                            if head == "noexcept"
                                || (macro_word(head) && open >= 2 && word(open - 2) != "(")
                            {
                                k = open - 1;
                                continue;
                            }
                        }
                        break;
                    } else {
                        break;
                    }
                }
                let declarator = word(k.wrapping_sub(1)) == ")" && {
                    let open = words[k - 1].after;
                    if open < k - 1 {
                        let head = word(open.wrapping_sub(1));
                        (ident(head) && !c_keyword(head))
                            || (head == ")"
                                && open >= 2
                                && words[open - 1].after < open - 1
                                && word(words[open - 1].after.wrapping_sub(1)) == "operator")
                    } else {
                        false
                    }
                };
                if declarator {
                    for _ in 0..8 {
                        if macro_word(word(after)) {
                            after = if word(after + 1) == "(" {
                                words[after + 1].after
                            } else {
                                after + 1
                            };
                        } else {
                            break;
                        }
                    }
                }
                let field_attr = next == "("
                    && ident(prev)
                    && !c_keyword(prev)
                    && (ident(before) || matches!(before, "*" | "&" | ">"))
                    && !matches!(
                        before,
                        "static"
                            | "virtual"
                            | "inline"
                            | "constexpr"
                            | "consteval"
                            | "constinit"
                            | "explicit"
                            | "extern"
                            | "friend"
                            | "const"
                            | "volatile"
                            | "mutable"
                            | "register"
                            | "thread_local"
                            | "unsigned"
                            | "signed"
                            | "long"
                            | "short"
                            | "struct"
                            | "class"
                            | "enum"
                            | "union"
                            | "typedef"
                            | "typename"
                            | "using"
                    );
                let starts_member = matches!(
                    next,
                    "public"
                        | "private"
                        | "protected"
                        | "template"
                        | "struct"
                        | "class"
                        | "union"
                        | "enum"
                        | "using"
                        | "friend"
                        | "typedef"
                        | "static"
                        | "virtual"
                        | "inline"
                        | "constexpr"
                        | "explicit"
                        | "const"
                        | "volatile"
                        | "mutable"
                        | "unsigned"
                        | "signed"
                        | "long"
                        | "short"
                ) || ident(word(i + 2))
                    || matches!(word(i + 2), "*" | "&" | "<")
                    || (word(i + 2) == ":" && word(i + 3) == ":");
                let alone = matches!(prev, "" | "{" | "}" | ";" | ":")
                    && (next == "namespace"
                        || (braces.last() == Some(&true) && ident(next) && starts_member))
                    && (i == 0 || text[words[i - 1].start + prev.len()..t.start].contains('\n'))
                    && text[t.start + w.len()..words[i + 1].start].contains('\n');
                if alone
                    || (declarator
                        && matches!(word(after), ";" | ":" | "{" | "=" | "override" | "final"))
                    || (field_attr && matches!(word(after), ";" | "="))
                {
                    end = after;
                }
            }
            _ => {}
        }
        if end > i {
            let last = &words[end - 1];
            let bytes = out.get_or_insert_with(|| text.as_bytes().to_vec());
            for c in &mut bytes[words[i].start..last.start + last.word.len()] {
                if !matches!(*c, b'\n' | b'\r') {
                    *c = b' ';
                }
            }
            i = end + usize::from(skip_name);
        } else {
            i += 1;
        }
    }
    (
        out.and_then(|v| String::from_utf8(v).ok())
            .map_or(Cow::Borrowed(text), Cow::Owned),
        cpp,
    )
}

pub fn walk(cx: &mut Cx, root: Node) {
    let mut w = Walker {
        cx,
        type_params: Vec::new(),
        namespaces: Vec::new(),
    };
    w.visit_all(root);
}

struct Walker<'c, 's> {
    cx: &'c mut Cx<'s>,
    type_params: Vec<Sym>,
    namespaces: Vec<TyId>,
}

/// Types whose first argument is what using them gives.
const POINTERS: &[&str] = &["unique_ptr", "shared_ptr", "weak_ptr", "reference_wrapper"];
const SEQUENCES: &[&str] = &[
    "vector",
    "list",
    "deque",
    "set",
    "unordered_set",
    "multiset",
    "array",
    "span",
    "optional",
    "queue",
    "stack",
    "initializer_list",
    "future",
    "atomic",
];
const MAPS: &[&str] = &["map", "unordered_map", "multimap", "unordered_multimap"];

/// A declarator taken apart: the name it introduces and what is wrapped
/// around it.
struct Declared<'t> {
    name: Option<Node<'t>>,
    function: Option<Node<'t>>,
    is_array: bool,
    /// `(*name)(...)`: a variable that holds a function.
    is_pointer: bool,
    /// Pointer indirection levels on the declared value or return type.
    ptr_depth: u8,
}

fn unwrap_declarator(node: Node) -> Declared {
    let mut out = Declared {
        name: None,
        function: None,
        is_array: false,
        is_pointer: false,
        ptr_depth: 0,
    };
    let mut next = Some(node);
    while let Some(node) = next {
        next = match node.kind() {
            "function_declarator" => {
                out.function = Some(node);
                out.is_pointer = false;
                field(node, "declarator")
            }
            "array_declarator" | "abstract_array_declarator" => {
                out.is_array = true;
                field(node, "declarator")
            }
            "pointer_declarator" | "abstract_pointer_declarator" => {
                if out.function.is_some() {
                    out.is_pointer = true;
                } else {
                    out.ptr_depth = out.ptr_depth.saturating_add(1);
                }
                field(node, "declarator")
            }
            "init_declarator" => field(node, "declarator"),
            "reference_declarator"
            | "abstract_reference_declarator"
            | "parenthesized_declarator"
            | "attributed_declarator" => children(node).first().copied(),
            _ => {
                out.name = Some(node);
                None
            }
        };
    }
    out
}

impl<'t> Walker<'_, '_> {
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

    fn unqualified(&mut self, node: Node, kind: RefKind, args: u8) -> TyId {
        let ty = self.cx.use_name(node, kind, args);
        if self.namespaces.is_empty() || !matches!(self.cx.ty_of(ty), Ty::Name(..)) {
            return ty;
        }
        let scoped = self.cx.ty(Ty::Scoped(ty, self.namespaces.clone().into()));
        if let Some(r) = self.cx.refs.last_mut().filter(|r| r.target == ty) {
            r.target = scoped;
        }
        scoped
    }

    fn visit_inner(&mut self, node: Node<'t>, kind: RefKind, args: u8) -> TyId {
        match node.kind() {
            "preproc_include" => {
                self.include(node);
                UNKNOWN
            }
            "preproc_def" | "preproc_function_def" => {
                if let Some(name) = field(node, "name") {
                    let def = self.cx.define_as_top(Kind::Macro, name, node);
                    let end = field(node, "parameters").unwrap_or(name).end_byte();
                    self.cx.sign(def, node, end);
                    if let Some(value) = field(node, "value") {
                        self.macro_body(def, value, field(node, "parameters"));
                    }
                }
                UNKNOWN
            }
            "friend_declaration"
                if child_of(node, "class").is_some() || child_of(node, "struct").is_some() =>
            {
                if let Some(name) = child_of(node, "type_identifier") {
                    // An unqualified friend introduces a name in the nearest namespace.
                    let mut scope = self.cx.cur;
                    while let Some(i) = scope {
                        let d = &self.cx.defs[i as usize];
                        if d.kind == Kind::Module {
                            break;
                        }
                        scope = d.parent;
                    }
                    self.forward(node, name, scope);
                } else {
                    self.visit_all(node);
                }
                UNKNOWN
            }
            "function_definition" => {
                self.function(node);
                UNKNOWN
            }
            "declaration" | "field_declaration" => {
                self.declaration(node);
                UNKNOWN
            }
            "type_definition" => {
                self.typedef(node);
                UNKNOWN
            }
            "alias_declaration" => {
                if let Some(name) = field(node, "name") {
                    let def = self.cx.define(Kind::Type, name, node);
                    self.cx.sign(def, node, node.end_byte());
                    let ty = field(node, "type").map_or(UNKNOWN, |t| self.type_of(t));
                    self.cx.def_mut(def).ty = ty;
                }
                UNKNOWN
            }
            "namespace_definition" => {
                self.namespace(node);
                UNKNOWN
            }
            "using_declaration" => {
                self.using(node);
                UNKNOWN
            }
            "template_declaration" => {
                let count = self.type_params.len();
                for param in field(node, "parameters").map(children).unwrap_or_default() {
                    if let Some(name) = child_of(param, "type_identifier") {
                        let sym = self.cx.node_sym(name);
                        self.type_params.push(sym);
                    }
                }
                for child in children(node) {
                    if child.kind() != "template_parameter_list" {
                        self.visit(child);
                    }
                }
                self.type_params.truncate(count);
                UNKNOWN
            }
            "struct_specifier" | "class_specifier" | "union_specifier" | "enum_specifier" => {
                if field(node, "body").is_none()
                    && !self.cx.in_function()
                    && let Some(name) =
                        field(node, "name").filter(|n| n.kind() == "type_identifier")
                {
                    self.forward(node, name, self.cx.cur);
                    return UNKNOWN;
                }
                self.type_of(node)
            }

            "identifier" => self.unqualified(node, kind, args),
            "this" => match self.cx.encl.checked_sub(1) {
                Some(class) if self.cx.defs[class as usize].kind.is_type() => {
                    self.cx.ty(Ty::SelfInst(class))
                }
                _ => self.owner_value(),
            },
            "qualified_identifier" => self.qualified(node, kind, args),
            "template_function" | "template_method" => {
                if let Some(types) = field(node, "arguments") {
                    self.visit_types(types);
                }
                self.name_child(node, kind, args)
            }
            "field_expression" => {
                let object = self.visit_field(node, "argument");
                match field(node, "field") {
                    Some(name) if name.kind() == "field_identifier" => {
                        self.cx.use_attr(object, name, kind, args)
                    }
                    Some(name) => {
                        let name = field(name, "name").unwrap_or(name);
                        self.cx.use_attr(object, name, kind, args)
                    }
                    None => UNKNOWN,
                }
            }
            "call_expression" => {
                let list = field(node, "arguments").map(children).unwrap_or_default();
                let count = list.len().min(254) as u8;
                let function = field(node, "function");
                if let Some(f) = function
                    && field(f, "scope").is_some_and(|s| self.cx.text(s) == "std")
                    && let Some(template) = field(f, "name")
                    && field(template, "name")
                        .is_some_and(|n| matches!(self.cx.text(n), "make_unique" | "make_shared"))
                {
                    let types = field(template, "arguments")
                        .map(children)
                        .unwrap_or_default();
                    let ty = types.first().map_or(UNKNOWN, |t| self.type_of(*t));
                    for t in types.into_iter().skip(1) {
                        self.type_of(t);
                    }
                    let args: Vec<_> = list.into_iter().map(|a| self.visit(a)).collect();
                    self.cx.constructor(ty, node, &args, count);
                    return ty;
                }
                let callee = function.map_or(UNKNOWN, |f| self.visit_as(f, RefKind::Call, count));
                let callee = if self.cx.lang == Lang::Cpp
                    && matches!(
                        self.cx.ty_of(callee),
                        Ty::Inst(_) | Ty::Applied(..) | Ty::SelfInst(_)
                    ) {
                    let sym = self.cx.sym("operator()");
                    let method = self.cx.attr(callee, sym);
                    self.cx.refer(sym, method, RefKind::Call, node, count);
                    method
                } else {
                    callee
                };
                let end = self.cx.refs.len();
                let values: Vec<_> = list.into_iter().map(|a| self.visit(a)).collect();
                if self.cx.lang == Lang::Cpp {
                    self.cx.call_ref(end, callee, &values);
                }
                self.cx.call(callee, &values)
            }
            "new_expression" | "compound_literal_expression" if self.cx.lang == Lang::Cpp => {
                let first = self.cx.refs.len();
                let ty = field(node, "type").map_or(UNKNOWN, |t| self.type_of(t));
                if let Some(r) = self.cx.refs.get_mut(first) {
                    r.kind = RefKind::Call;
                }
                let args = field(node, "arguments").or_else(|| field(node, "value"));
                self.construct(ty, node, args);
                ty
            }
            "cast_expression" | "compound_literal_expression" => {
                let ty = field(node, "type").map_or(UNKNOWN, |t| self.type_of(t));
                self.visit_field(node, "value");
                ty
            }
            "type_descriptor" => self.type_of(node),
            "lambda_expression" => {
                self.cx.enter_function();
                for child in children(node) {
                    if child.kind() == "abstract_function_declarator" {
                        self.params(field(child, "parameters"));
                    } else {
                        self.visit(child);
                    }
                }
                self.cx.leave_function();
                EXTERNAL
            }
            "pointer_expression" => {
                let ty = self.visit_field(node, "argument");
                let op = field(node, "operator")
                    .map(|o| self.cx.text(o))
                    .unwrap_or_else(|| self.cx.text(node).trim_start().get(..1).unwrap_or(""));
                match (op, self.cx.ty_of(ty)) {
                    ("&", Ty::Builtin(_)) => self.pointer_type(ty, 1),
                    ("*", Ty::Builtin(sym)) => {
                        let text = self.cx.sym_text(*sym);
                        match text.strip_suffix('*') {
                            Some(inner) if !inner.is_empty() => {
                                let inner = inner.to_string();
                                self.cx.builtin(&inner)
                            }
                            _ => ty,
                        }
                    }
                    _ => ty,
                }
            }
            "parenthesized_expression" => {
                children(node).first().map_or(UNKNOWN, |c| self.visit(*c))
            }
            "subscript_expression" => {
                let object = self.visit_field(node, "argument");
                for child in children(node).into_iter().skip(1) {
                    self.visit(child);
                }
                self.cx.wrap(object, Ty::Index)
            }
            "conditional_expression" => {
                self.visit_field(node, "condition");
                let yes = self.visit_field(node, "consequence");
                let no = self.visit_field(node, "alternative");
                self.cx.union([yes, no])
            }
            "assignment_expression" => {
                let left = self.visit_field(node, "left");
                self.visit_field(node, "right");
                left
            }
            "for_range_loop" => {
                let source = self.visit_field(node, "right");
                self.cx.enter_block();
                let declared = field(node, "type").map_or(UNKNOWN, |t| self.type_of(t));
                let item = self.cx.wrap(source, Ty::Elem);
                let is_auto = field(node, "type").is_some_and(|t| self.cx.text(t) == "auto");
                let ty = if is_auto { item } else { declared };
                if let Some(name) =
                    field(node, "declarator").and_then(|d| unwrap_declarator(d).name)
                {
                    let sym = self.cx.node_sym(name);
                    self.cx.declare(sym, ty);
                }
                self.visit_field(node, "body");
                self.cx.leave_block();
                UNKNOWN
            }
            "compound_statement" | "for_statement" | "case_statement" => {
                let count = self.namespaces.len();
                self.cx.enter_block();
                self.visit_all(node);
                self.namespaces.truncate(count);
                self.cx.leave_block();
                UNKNOWN
            }
            "catch_clause" => {
                self.cx.enter_block();
                self.params(field(node, "parameters"));
                self.visit_field(node, "body");
                self.cx.leave_block();
                UNKNOWN
            }
            "initializer_pair" => {
                self.visit_field(node, "value");
                UNKNOWN
            }
            "labeled_statement" => {
                for child in children(node).into_iter().skip(1) {
                    self.visit(child);
                }
                UNKNOWN
            }
            "goto_statement" | "access_specifier" | "preproc_call" => UNKNOWN,
            "preproc_ifdef" => {
                let name = field(node, "name");
                for child in children(node) {
                    if Some(child) != name {
                        self.visit(child);
                    }
                }
                UNKNOWN
            }
            "binary_expression" | "unary_expression" | "update_expression" => {
                self.visit_all(node);
                EXTERNAL
            }
            "number_literal" if self.cx.text(node).bytes().all(|b| b.is_ascii_digit()) => {
                self.cx.builtin("int")
            }
            "string_literal" | "concatenated_string" => self.cx.builtin("char*"),
            "char_literal" => self.cx.builtin("char"),
            "true" | "false" => self.cx.builtin("bool"),
            k if k.ends_with("_literal") || matches!(k, "true" | "false" | "null") => EXTERNAL,
            "type_identifier" | "sized_type_specifier" | "primitive_type" | "template_type" => {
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
            if child.kind() == "type_descriptor" {
                self.type_of(child);
            } else {
                self.visit(child);
            }
        }
    }

    fn name_child(&mut self, node: Node<'t>, kind: RefKind, args: u8) -> TyId {
        field(node, "name").map_or(UNKNOWN, |n| self.visit_as(n, kind, args))
    }

    /// `this` in a member that is written outside of its class.
    fn owner_value(&mut self) -> TyId {
        let owner = self.cx.cur.and_then(|c| self.cx.defs[c as usize].owner);
        owner.map_or(UNKNOWN, |o| self.cx.ty(Ty::Inst(o)))
    }

    fn include(&mut self, node: Node<'t>) {
        let Some(path) = field(node, "path") else {
            return;
        };
        // <...> may still be this project's own public header.
        let text = self.cx.text(path).trim_matches(['"', '<', '>']);
        let module = self.cx.sym(text);
        let alias = self.cx.sym("*");
        self.cx.imports.push(Import {
            module,
            level: 0,
            what: What::All,
            alias,
            encl: 0,
            local: false,
            reexport: true,
            binds: false,
            line: line_of(node),
        });
    }

    /// Macro bodies are plain text to the parser, so pick out the names.
    fn macro_body(&mut self, def: u32, value: Node<'t>, params: Option<Node<'t>>) {
        let params: rustc_hash::FxHashSet<_> = params
            .map(children)
            .unwrap_or_default()
            .into_iter()
            .map(|n| self.cx.text(n))
            .collect();
        let text = self.cx.text(value);
        let bytes = text.as_bytes();
        let mut line = line_of(value);
        let mut base = None;
        let mut member = false;
        let mut paste = false;
        let mut i = 0;
        while let Some(&b) = bytes.get(i) {
            let start = i;
            i += 1;
            match b {
                b'\n' => {
                    line += 1;
                    continue;
                }
                b' ' | b'\t' | b'\r' | b'\\' => continue,
                b'/' if bytes.get(i) == Some(&b'/') => break,
                b'/' if bytes.get(i) == Some(&b'*') => {
                    while i < bytes.len() && !bytes[i..].starts_with(b"*/") {
                        line += u32::from(bytes[i] == b'\n');
                        i += 1;
                    }
                    i += 2;
                    continue;
                }
                b'"' | b'\'' => {
                    while let Some(&c) = bytes.get(i) {
                        i += 1;
                        if c == b {
                            break;
                        }
                        if c == b'\\' {
                            i += 1;
                        }
                        line += u32::from(c == b'\n');
                    }
                }
                b'#' => {
                    paste = true;
                    continue;
                }
                b'.' | b'-' if b == b'.' || bytes.get(i) == Some(&b'>') => {
                    i += usize::from(b == b'-');
                    member = true;
                    continue;
                }
                c if c.is_ascii_alphanumeric() || c == b'_' => {
                    while bytes
                        .get(i)
                        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                    {
                        i += 1;
                    }
                    let word = &text[start..i];
                    let after = text[i..].trim_start();
                    if !paste
                        && !after.starts_with("##")
                        && !c.is_ascii_digit()
                        && !params.contains(word)
                        && word != "__VA_ARGS__"
                    {
                        let sym = self.cx.sym(word);
                        let target = if member {
                            self.cx.attr(base.unwrap_or(UNKNOWN), sym)
                        } else {
                            self.cx.ty(Ty::Name(sym, 0))
                        };
                        let kind = if after.starts_with('(') {
                            RefKind::Call
                        } else {
                            RefKind::Value
                        };
                        self.cx.refs.push(Ref {
                            name: sym,
                            target,
                            kind,
                            line,
                            from: Some(def),
                            args: NO_ARGS,
                        });
                        base = Some(target);
                        member = false;
                        continue;
                    }
                }
                _ => {}
            }
            base = None;
            member = false;
            paste = false;
        }
    }

    fn namespace(&mut self, node: Node<'t>) {
        let Some(body) = field(node, "body") else {
            return;
        };
        let Some(name) = field(node, "name") else {
            // Unnamed: its contents are private to this file.
            let first = self.cx.defs.len();
            self.visit_all(body);
            for def in &mut self.cx.defs[first..] {
                def.flags |= flag::PRIVATE;
            }
            return;
        };
        let parts = match name.kind() {
            "nested_namespace_specifier" => children(name),
            _ => vec![name],
        };
        let (cur, encl) = (self.cx.cur, self.cx.encl);
        for part in parts {
            let def = self.cx.define(Kind::Module, part, node);
            self.cx.sign(def, node, body.start_byte());
            (self.cx.cur, self.cx.encl) = (Some(def), def + 1);
        }
        self.visit_all(body);
        (self.cx.cur, self.cx.encl) = (cur, encl);
    }

    fn using(&mut self, node: Node<'t>) {
        let Some(path) = children(node).first().copied() else {
            return;
        };
        let is_namespace = child_of(node, "namespace").is_some();
        let ty = match path.kind() {
            "qualified_identifier" => self.qualified(path, RefKind::Import, NO_ARGS),
            _ => self.cx.use_name(path, RefKind::Import, NO_ARGS),
        };
        if self.cx.in_function() && is_namespace {
            if self.namespaces.len() < 32 {
                self.namespaces.push(ty);
            }
            return;
        }
        let what = if is_namespace {
            What::Glob(ty)
        } else {
            What::Path(ty)
        };
        let mut name = path;
        while let Some(inner) = field(name, "name") {
            name = inner;
        }
        let alias = match is_namespace {
            true => self.cx.sym("*"),
            false => self.cx.node_sym(name),
        };
        let module = self.cx.sym("");
        let index = self.cx.imports.len() as u32;
        let local = self.cx.in_function();
        self.cx.imports.push(Import {
            module,
            level: 0,
            what,
            alias,
            encl: self.cx.encl,
            local,
            reexport: true,
            binds: true,
            line: line_of(node),
        });
        if local && !is_namespace {
            let ty = self.cx.ty(Ty::Import(index));
            self.cx.declare(alias, ty);
        }
    }

    fn qualified(&mut self, node: Node<'t>, kind: RefKind, args: u8) -> TyId {
        let scope = field(node, "scope");
        let Some(name) = field(node, "name") else {
            return UNKNOWN;
        };
        let Some(scope) = scope else {
            return self.visit_as(name, kind, args);
        };
        let mut object = self.scope_value(scope);
        let mut name = name;
        while name.kind() == "qualified_identifier" {
            if let Some(inner) = field(name, "scope") {
                object = self.attr_of(object, inner, RefKind::Type, NO_ARGS);
            }
            match field(name, "name") {
                Some(next) => name = next,
                None => return object,
            }
        }
        self.attr_of(object, name, kind, args)
    }

    fn attr_of(&mut self, object: TyId, name: Node<'t>, kind: RefKind, args: u8) -> TyId {
        match name.kind() {
            "template_function" | "template_type" | "template_method" => {
                if let Some(types) = field(name, "arguments") {
                    self.visit_types(types);
                }
                match field(name, "name") {
                    Some(name) => self.cx.use_attr(object, name, kind, args),
                    None => UNKNOWN,
                }
            }
            _ => self.cx.use_attr(object, name, kind, args),
        }
    }

    /// The namespace or class before `::`.
    fn scope_value(&mut self, node: Node<'t>) -> TyId {
        match node.kind() {
            "namespace_identifier" | "identifier" | "type_identifier" => {
                if self.cx.text(node) == "std" {
                    return EXTERNAL;
                }
                self.cx.use_name(node, RefKind::Type, NO_ARGS)
            }
            _ => {
                let ty = self.type_of(node);
                match *self.cx.ty_of(ty) {
                    Ty::Inst(class) => class,
                    _ => ty,
                }
            }
        }
    }

    fn forward(&mut self, node: Node, name: Node, parent: Option<u32>) -> u32 {
        let kind = if node.kind() == "enum_specifier" {
            Kind::Enum
        } else if node.kind() == "class_specifier" || child_of(node, "class").is_some() {
            Kind::Class
        } else {
            Kind::Struct
        };
        let def = self.cx.define(kind, name, node);
        self.cx.def_mut(def).parent = parent;
        self.cx.flag(def, flag::DECL);
        self.cx.sign(def, node, node.end_byte());
        def
    }

    fn function(&mut self, node: Node<'t>) {
        let declared = field(node, "declarator").map(unwrap_declarator);
        let Some((name, function, ptr_depth)) =
            declared.and_then(|d| Some((d.name?, d.function?, d.ptr_depth)))
        else {
            self.visit_all(node);
            return;
        };
        let body = field(node, "body");
        let end = body.map_or(node.end_byte(), |b| b.start_byte());
        // A return-type-less macro with two bare names and a compound body
        // has the shape of a suite/fixture test, not a normal function.
        if self.cx.lang == Lang::Cpp
            && !self
                .cx
                .cur
                .is_some_and(|c| self.cx.defs[c as usize].kind.is_type())
            && field(node, "type").is_none()
            && name.kind() == "identifier"
            && macro_word(self.cx.text(name))
            && let Some(body) = body
            && let Some(params) = field(function, "parameters")
            && let [suite, case] = children(params).as_slice()
            && let Some(first) = field(*suite, "type")
            && let Some(second) = field(*case, "type")
            && self.cx.text(first) == self.cx.text(*suite)
            && self.cx.text(second) == self.cx.text(*case)
        {
            let title = format!("{}.{}", self.cx.text(first), self.cx.text(second));
            let sym = self.cx.sym(&title);
            let def = self.cx.define_as(Kind::Test, sym, name, node);
            self.cx.flag(def, flag::TEST);
            self.cx.sign(def, node, end);
            let encl = self.cx.encl;
            if self.cx.text(name).contains('_') {
                let fixture = self.scope_value(first);
                self.cx.def_mut(def).owner = Some(fixture);
                self.cx.encl = def + 1;
            }
            let cur = self.cx.cur.replace(def);
            self.cx.enter_function();
            self.visit(body);
            self.cx.leave_function();
            (self.cx.cur, self.cx.encl) = (cur, encl);
            return;
        }
        self.callable(node, name, function, ptr_depth, end, body);
    }

    /// A function or method, with or without a body.
    fn callable(
        &mut self,
        node: Node<'t>,
        name: Node<'t>,
        function: Node<'t>,
        ptr_depth: u8,
        end: usize,
        body: Option<Node<'t>>,
    ) {
        // `int Foo::bar()` belongs to Foo.
        let mut owner = None;
        let mut last = name;
        while last.kind() == "qualified_identifier" {
            if let Some(scope) = field(last, "scope") {
                owner = Some(match owner {
                    Some(outer) => self.attr_of(outer, scope, RefKind::Type, NO_ARGS),
                    None => self.scope_value(scope),
                });
            }
            match field(last, "name") {
                Some(inner) => last = inner,
                None => break,
            }
        }
        if last.kind().starts_with("template_") {
            last = field(last, "name").unwrap_or(last);
        }
        let in_class = self
            .cx
            .cur
            .is_some_and(|c| self.cx.defs[c as usize].kind.is_type());
        let kind = match owner {
            None if !in_class => Kind::Function,
            _ => Kind::Method,
        };
        let def = self.cx.define(kind, last, node);
        self.cx.sign(def, node, end);
        self.cx.def_mut(def).owner = owner;
        if kind == Kind::Method
            && (child_of(node, "virtual").is_some()
                || child_of(function, "virtual_specifier").is_some())
        {
            self.cx.flag(def, flag::VIRTUAL);
        }
        if body.is_none() {
            self.cx.flag(def, flag::DECL);
        }
        if kind == Kind::Function && self.is_static(node) {
            self.cx.flag(def, flag::PRIVATE);
        }
        let ret = field(node, "type").map_or(NOTHING, |t| self.type_of(t));
        let ret = self.pointer_type(ret, ptr_depth);
        let cur = self.cx.cur.replace(def);
        self.cx.enter_function();
        let encl = self.cx.encl;
        if owner.is_some() {
            // Members can be used without `this->`.
            self.cx.encl = def + 1;
        }
        let (params, required, variadic) = self.params(field(function, "parameters"));
        if let Some(list) = child_of(node, "field_initializer_list") {
            for item in children(list) {
                for part in children(item) {
                    match part.kind() {
                        "field_identifier" => {
                            let own = self.this_value();
                            self.cx.use_attr(own, part, RefKind::Value, NO_ARGS);
                        }
                        _ => {
                            self.visit(part);
                        }
                    }
                }
            }
        }
        if let Some(body) = body {
            self.visit(body);
        }
        self.cx.leave_function();
        (self.cx.cur, self.cx.encl) = (cur, encl);
        let d = self.cx.def_mut(def);
        d.params = params;
        d.ty = ret;
        d.min_args = required;
        if variadic {
            d.flags |= flag::VARIADIC;
        }
    }

    fn this_value(&mut self) -> TyId {
        match self.owner_value() {
            UNKNOWN => match self.cx.encl.checked_sub(1) {
                Some(class) => self.cx.ty(Ty::SelfInst(class)),
                None => UNKNOWN,
            },
            own => own,
        }
    }

    fn is_static(&self, node: Node<'t>) -> bool {
        children(node)
            .iter()
            .any(|c| c.kind() == "storage_class_specifier" && self.cx.text(*c) == "static")
    }

    fn pointer_type(&mut self, ty: TyId, ptr_depth: u8) -> TyId {
        if ptr_depth == 0 {
            return ty;
        }
        if let Ty::Builtin(sym) = *self.cx.ty_of(ty) {
            let mut name = self.cx.sym_text(sym).to_string();
            for _ in 0..ptr_depth.min(8) {
                name.push('*');
            }
            return self.cx.builtin(&name);
        }
        ty
    }

    fn params(&mut self, list: Option<Node<'t>>) -> (Vec<TyId>, u8, bool) {
        let mut out = Vec::new();
        let (mut required, mut variadic) = (0u8, false);
        for param in list.map(children).unwrap_or_default() {
            if param.kind() == "variadic_parameter" {
                variadic = true;
                continue;
            }
            if !param.kind().ends_with("parameter_declaration") {
                continue;
            }
            // `f(void)` takes nothing.
            if self.cx.text(param) == "void" {
                continue;
            }
            let mut ty = field(param, "type").map_or(UNKNOWN, |t| self.type_of(t));
            if let Some(declarator) = field(param, "declarator") {
                let declared = unwrap_declarator(declarator);
                if declared.is_array {
                    ty = self.cx.seq(ty);
                } else if !declared.is_pointer {
                    ty = self.pointer_type(ty, declared.ptr_depth);
                }
                if let Some(name) = declared.name.filter(|n| n.kind() == "identifier") {
                    let sym = self.cx.node_sym(name);
                    self.cx.declare(sym, ty);
                }
            }
            match field(param, "default_value") {
                Some(value) => {
                    self.visit(value);
                }
                None => required = required.saturating_add(1),
            }
            out.push(ty);
        }
        if list.and_then(|l| child_of(l, "...")).is_some() {
            variadic = true;
        }
        (out, required, variadic)
    }

    fn construct(&mut self, ty: TyId, node: Node, args: Option<Node<'t>>) {
        let values: Vec<_> = args
            .map(children)
            .unwrap_or_default()
            .into_iter()
            .map(|a| self.visit(a))
            .collect();
        self.cx
            .constructor(ty, node, &values, values.len().min(254) as u8);
    }

    fn declaration(&mut self, node: Node<'t>) {
        let ty_node = field(node, "type");
        let base = ty_node.map_or(UNKNOWN, |t| self.type_of(t));
        let is_auto = ty_node.is_some_and(|t| self.cx.text(t) == "auto");
        let in_class = self
            .cx
            .cur
            .is_some_and(|c| self.cx.defs[c as usize].kind.is_type())
            && !self.cx.in_function();
        let is_local = self.cx.in_function();
        for item in fields(node, "declarator") {
            let declared = unwrap_declarator(item);
            let Some(name) = declared.name else {
                continue;
            };
            if let Some(function) = declared.function
                && !declared.is_pointer
                && !is_local
            {
                self.callable(
                    node,
                    name,
                    function,
                    declared.ptr_depth,
                    node.end_byte(),
                    None,
                );
                continue;
            }
            let value = if self.cx.lang == Lang::Cpp
                && !is_auto
                && let Some(args) = field(item, "value")
                    .filter(|v| matches!(v.kind(), "argument_list" | "initializer_list"))
            {
                self.construct(base, name, Some(args));
                base
            } else {
                self.visit_field(item, "value")
            };
            let mut ty = if is_auto { value } else { base };
            if declared.is_array {
                ty = self.cx.seq(ty);
            } else if !is_auto && !declared.is_pointer {
                ty = self.pointer_type(ty, declared.ptr_depth);
            }
            if declared.is_pointer {
                ty = self.cx.ty(Ty::Fn(Box::default(), base));
            }
            if is_local {
                if name.kind() == "identifier" {
                    let sym = self.cx.node_sym(name);
                    self.cx.declare(sym, ty);
                }
                continue;
            }
            if name.kind() == "qualified_identifier" {
                // The body of a static member.
                self.qualified(name, RefKind::Value, NO_ARGS);
                continue;
            }
            let kind = if in_class { Kind::Field } else { Kind::Var };
            let def = self.cx.define(kind, name, node);
            self.cx.sign(def, node, node.end_byte());
            self.cx.def_mut(def).ty = ty;
            if !in_class && self.is_static(node) {
                self.cx.flag(def, flag::PRIVATE);
            }
            let is_extern = children(node)
                .iter()
                .any(|c| c.kind() == "storage_class_specifier" && self.cx.text(*c) == "extern");
            if is_extern {
                self.cx.flag(def, flag::DECL);
            }
        }
        // `Type name(args)` can hide an initializer in a default value.
        self.visit_field(node, "default_value");
    }

    fn typedef(&mut self, node: Node<'t>) {
        let Some(ty_node) = field(node, "type") else {
            return;
        };
        // A direct C typedef may itself introduce an incomplete tag.
        let ty = if self.cx.lang == Lang::C
            && matches!(
                ty_node.kind(),
                "struct_specifier" | "union_specifier" | "enum_specifier"
            )
            && field(ty_node, "body").is_none()
            && let Some(name) = field(ty_node, "name")
            && field(node, "declarator").is_some_and(|d| d.kind() == "type_identifier")
        {
            let id = self.forward(ty_node, name, self.cx.cur);
            self.cx.ty(Ty::SelfInst(id))
        } else {
            self.type_of(ty_node)
        };
        let tag = match *self.cx.ty_of(ty) {
            Ty::SelfInst(id) => Some(id),
            _ => None,
        };
        for item in fields(node, "declarator") {
            let declared = unwrap_declarator(item);
            let Some(name) = declared.name else {
                continue;
            };
            // `typedef struct Foo {...} Foo;` is one thing to a reader.
            if let Some(id) = tag
                && item == name
            {
                let sym = self.cx.node_sym(name);
                if self.cx.defs[id as usize].name == sym {
                    let d = self.cx.def_mut(id);
                    d.sig_end_line = line_of(name);
                    d.end_line = end_line_of(node);
                    continue;
                }
            }
            let def = self.cx.define(Kind::Type, name, node);
            if tag.is_some() && item == name {
                self.cx.flag(def, flag::TAG_ALIAS);
            }
            let end = field(ty_node, "body").map_or(node.end_byte(), |b| b.start_byte());
            self.cx.sign(def, node, end);
            self.cx.def_mut(def).ty = match declared.function {
                Some(function) => {
                    self.cx.enter_function();
                    self.params(field(function, "parameters"));
                    self.cx.leave_function();
                    self.cx.ty(Ty::Fn(Box::default(), ty))
                }
                None => ty,
            };
        }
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
            "type_identifier" | "identifier" | "namespace_identifier" => {
                let sym = self.cx.node_sym(node);
                if self.type_params.contains(&sym) {
                    return self.cx.ty(Ty::Param(sym, UNKNOWN));
                }
                let class = self.unqualified(node, RefKind::Type, NO_ARGS);
                self.cx.wrap(class, Ty::Inst)
            }
            "qualified_identifier" => {
                // Look inside `std::vector<Foo>` before giving up on `std`.
                let name = field(node, "name");
                let is_std = field(node, "scope").is_some_and(|s| self.cx.text(s) == "std");
                if let (true, Some(name)) = (is_std, name) {
                    return match name.kind() {
                        "template_type" => self.template(name, EXTERNAL),
                        _ => self.cx.builtin(self.cx.text(node)),
                    };
                }
                if let Some(template) = name.filter(|n| n.kind() == "template_type")
                    && let Some(scope) = field(node, "scope")
                    && let Some(ident) = field(template, "name")
                {
                    let object = self.scope_value(scope);
                    let class = self.cx.use_attr(object, ident, RefKind::Type, NO_ARGS);
                    return self.template(template, class);
                }
                let class = self.qualified(node, RefKind::Type, NO_ARGS);
                self.cx.wrap(class, Ty::Inst)
            }
            "template_type" => {
                let class = match field(node, "name") {
                    Some(name) => self.cx.use_name(name, RefKind::Type, NO_ARGS),
                    None => UNKNOWN,
                };
                self.template(node, class)
            }
            "struct_specifier" | "class_specifier" | "union_specifier" | "enum_specifier" => {
                self.record(node)
            }
            "type_descriptor" => field(node, "type").map_or(UNKNOWN, |t| self.type_of(t)),
            "primitive_type" | "sized_type_specifier" => self.cx.builtin(self.cx.text(node)),
            "placeholder_type_specifier" | "auto" => UNKNOWN,
            "decltype" => {
                self.visit_all(node);
                UNKNOWN
            }
            _ => {
                self.visit_all(node);
                UNKNOWN
            }
        }
    }

    fn template(&mut self, node: Node<'t>, class: TyId) -> TyId {
        let mut args = Vec::new();
        for arg in field(node, "arguments").map(children).unwrap_or_default() {
            args.push(match arg.kind() {
                "type_descriptor" => self.type_of(arg),
                _ => self.visit(arg),
            });
        }
        let first = args.first().copied().unwrap_or(UNKNOWN);
        match field(node, "name").map_or("", |n| self.cx.text(n)) {
            n if POINTERS.contains(&n) => first,
            n if SEQUENCES.contains(&n) => self.cx.seq(first),
            n if MAPS.contains(&n) => {
                let value = args.get(1).copied().unwrap_or(UNKNOWN);
                self.cx.ty(Ty::Map(first, value))
            }
            _ => {
                let base = self.cx.wrap(class, Ty::Inst);
                self.cx.wrap(base, |b| Ty::Applied(b, args.into()))
            }
        }
    }

    /// `struct Foo {...}` defines Foo, `struct Foo` alone uses it.
    fn record(&mut self, node: Node<'t>) -> TyId {
        let name = field(node, "name");
        let Some(body) = field(node, "body") else {
            return name.map_or(UNKNOWN, |n| self.type_of(n));
        };
        let kind = match node.kind() {
            "enum_specifier" => Kind::Enum,
            "class_specifier" => Kind::Class,
            _ => Kind::Struct,
        };
        let def = match name {
            Some(name) => self.cx.define(kind, name, node),
            None => {
                // Named by the typedef or variable that follows it.
                let after = node.parent().filter(|p| p.kind() == "type_definition");
                let after = after.and_then(|p| field(p, "declarator"));
                match after.and_then(|d| unwrap_declarator(d).name) {
                    Some(name) => self.cx.define(kind, name, node),
                    None => {
                        let sym = self.cx.sym("<anonymous>");
                        self.cx.define_as(kind, sym, node, node)
                    }
                }
            }
        };
        self.cx.sign(def, node, body.start_byte());
        let params = self
            .type_params
            .iter()
            .map(|s| self.cx.ty(Ty::Param(*s, UNKNOWN)))
            .collect();
        self.cx.def_mut(def).type_params = params;
        let own = self.cx.ty(Ty::SelfInst(def));
        if self.cx.in_function()
            && let Some(name) = name
        {
            let sym = self.cx.node_sym(name);
            let ty = self.cx.ty(Ty::Def(def));
            self.cx.declare(sym, ty);
        }
        if let Some(bases) = child_of(node, "base_class_clause") {
            for base in children(bases) {
                if base.kind() == "access_specifier" {
                    continue;
                }
                let first = self.cx.refs.len();
                let ty = self.type_of(base);
                if let Some(r) = self.cx.refs.get_mut(first) {
                    r.kind = RefKind::Inherit;
                }
                self.cx.def_mut(def).bases.push(ty);
            }
        }
        let cur = self.cx.cur.replace(def);
        let encl = self.cx.encl;
        // Fields are not locals, even in a struct declared in a function.
        let frames = std::mem::replace(&mut self.cx.frames, vec![Frame::default()]);
        if kind == Kind::Enum {
            // `enum class` keeps its members to itself, a plain enum does not.
            let is_scoped = child_of(node, "class")
                .or(child_of(node, "struct"))
                .is_some();
            if is_scoped {
                self.cx.encl = def + 1;
            } else {
                self.cx.cur = cur;
            }
            for item in children(body) {
                let Some(name) = field(item, "name") else {
                    continue;
                };
                let member = self.cx.define(Kind::Member, name, item);
                self.cx.sign(member, item, item.end_byte());
                self.cx.def_mut(member).ty = own;
                self.visit_field(item, "value");
            }
        } else {
            self.cx.encl = def + 1;
            self.visit_all(body);
        }
        self.cx.frames = frames;
        (self.cx.cur, self.cx.encl) = (cur, encl);
        own
    }
}
