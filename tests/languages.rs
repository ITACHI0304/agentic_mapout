//! Resolution tests for Rust, Go, Java, C, C++ and evaluator bounds.

mod common;
use common::project;

#[test]
fn rust_result_map_err_binds_error_type() {
    let p = project(
        "=== Cargo.toml
[package]
name = \"demo\"
version = \"0.1.0\"
=== src/types.rs
pub struct Good;
impl Good {
    pub fn describe(&self) -> &'static str { \"ok\" } // good
}
pub struct Bad;
impl Bad {
    pub fn describe(&self) -> &'static str { \"err\" } // bad
}
=== src/lib.rs
mod types;
use types::{Bad, Good};
pub fn load(ok: bool) -> Result<Good, Bad> {
    if ok { Ok(Good) } else { Err(Bad) }
}
pub fn run() -> Result<Good, &'static str> {
    let g = Good;
    let _ = g.describe();
    load(false).map_err(|e| e.describe())
}
",
    );
    p.check("src/types.rs", "// good", &[("src/lib.rs", "g.describe()")]);
    p.check("src/types.rs", "// bad", &[("src/lib.rs", "map_err")]);
}

#[test]
fn rust_binary_submodule_crate_and_super_paths() {
    let p = project(
        "=== Cargo.toml
[package]
name = \"app\"
version = \"0.1.0\"
=== src/lib.rs
pub fn init() -> i32 {
    1
}
=== src/main.rs
mod cli;
pub fn init() -> i32 {
    2
}
fn main() { let _ = cli::start(); }
=== src/cli.rs
pub fn start() -> i32 {
    crate::init() + super::init()
}
",
    );
    p.check("src/lib.rs", "pub fn init", &[]);
    p.check(
        "src/main.rs",
        "pub fn init",
        &[("src/cli.rs", "crate::init")],
    );
}

#[test]
fn rust_inherent_method_shadows_trait_impl() {
    let p = project(
        "=== Cargo.toml
[package]
name = \"demo\"
version = \"0.1.0\"
=== src/lib.rs
mod model;
mod ext;
pub use model::{Item, Runner};
pub fn run_dyn(r: &dyn Runner) -> i32 {
    r.run()
}
=== src/model.rs
pub trait Runner {
    fn run(&self) -> i32; // trait
}
pub struct Item;
impl Item {
    pub fn run(&self) -> i32 { 1 } // inherent
}
=== src/ext.rs
use crate::model::{Item, Runner};
impl Runner for Item {
    fn run(&self) -> i32 { 2 } // impl
}
pub fn run_inherent(it: &Item) -> i32 {
    it.run()
}
pub fn run_trait(it: &Item) -> i32 {
    Runner::run(it)
}
",
    );
    p.check(
        "src/ext.rs",
        "// impl",
        &[("?src/lib.rs", "r.run()"), ("?src/ext.rs", "Runner::run")],
    );
    p.check("src/model.rs", "// inherent", &[("src/ext.rs", "it.run()")]);
    p.check(
        "src/model.rs",
        "// trait",
        &[("src/lib.rs", "r.run()"), ("src/ext.rs", "Runner::run")],
    );
}

#[test]
fn rust_inner_fn_after_call_shadows_outer() {
    let p = project(
        "=== Cargo.toml
[package]
name = \"demo\"
version = \"0.1.0\"
=== src/helper.rs
pub fn compute() -> i32 {
    1
}
=== src/lib.rs
mod helper;
use helper::compute;
pub fn outer() -> i32 {
    compute() // outer
}
pub fn shadowed() -> i32 {
    let v = compute(); // inner
    fn compute() -> i32 { 2 } // local
    v
}
",
    );
    p.check(
        "src/helper.rs",
        "pub fn compute",
        &[("src/lib.rs", "use helper"), ("src/lib.rs", "// outer")],
    );
    p.check("src/lib.rs", "// local", &[("src/lib.rs", "// inner")]);
}

#[test]
fn go_embedded_struct_shallowest_depth_wins() {
    let p = project(
        "=== deep.go
package app

type Deep struct{}

func (Deep) Save() int { return 1 }

type Mid struct{ Deep }

type Shallow struct{}

func (Shallow) Save() int { return 2 }
=== top.go
package app

type Top struct {
	Mid
	Shallow
}

func Run(t Top) int {
	return t.Save()
}
",
    );
    p.check("deep.go", "(Deep) Save", &[]);
    p.check("deep.go", "(Shallow) Save", &[("top.go", "t.Save()")]);
}

#[test]
fn go_build_ignored_generator_does_not_overwrite_package() {
    let p = project(
        "=== go.mod
module example.com/app
=== store/api.go
package store

func Open() {}
=== store/zgen.go
//go:build ignore

package main

func Open() {}
func main() { Open() }
=== main.go
package main

import s \"example.com/app/store\"

func main() {
	s.Open()
}
",
    );
    p.check(
        "store/zgen.go",
        "func Open",
        &[("store/zgen.go", "func main")],
    );
    p.check("store/api.go", "func Open", &[("main.go", "s.Open()")]);
}

#[test]
fn java_method_reference_prefers_method_over_field() {
    let p = project(
        "=== Box.java
public class Box {
    private int size;
    public Box(int size) { this.size = size; }
    public int size() { return size; }
}
=== Main.java
import java.util.function.Function;
public class Main {
    int run(Box b) {
        Function<Box, Integer> f = Box::size;
        return f.apply(b);
    }
}
",
    );
    p.check(
        "Box.java",
        "private int size",
        &[("Box.java", "this.size"), ("Box.java", "return size")],
    );
    p.check(
        "Box.java",
        "public int size()",
        &[("Main.java", "Box::size")],
    );
}

#[test]
fn java_qualified_outer_super_calls_parent() {
    let p = project(
        "=== Parent.java
public class Parent {
    public int run() { return 1; }
}
=== Outer.java
public class Outer extends Parent {
    @Override
    public int run() { return 2; }
    public class Inner {
        public int go() {
            return Outer.super.run();
        }
    }
}
",
    );
    p.check("Outer.java", "return 2", &[]);
    p.check(
        "Parent.java",
        "return 1",
        &[("Outer.java", "Outer.super.run")],
    );
}

#[test]
fn c_and_cpp_prepared_preserves_ordinary_code() {
    let p = project(
        "=== a.cc
int const GET(int x) { return x; }
void discard() { (void)GET(1); }
struct ID {
    int n;
};
struct ID get() const { return {}; }
struct Foo {
    ID
    value;
};
struct Bar { ID
 field; };
int use(Foo& f, Bar& b) {
    return f.value.n + b.field.n + get().n;
}
",
    );
    p.check("a.cc", "int const GET", &[("a.cc", "(void)GET(1)")]);
    p.check("a.cc", "struct ID get", &[("a.cc", "get().n")]);
    p.check("a.cc", "value;", &[("a.cc", "f.value")]);
    p.check("a.cc", "field;", &[("a.cc", "b.field")]);
    p.check(
        "a.cc",
        "struct ID {",
        &[
            ("a.cc", "struct ID get"),
            ("a.cc", "    ID"),
            ("a.cc", "struct Bar"),
        ],
    );
}

#[test]
fn cpp_ambiguous_using_namespace_variables() {
    let p = project(
        "=== a.hpp
namespace left {
    int count = 1; // left
}
namespace right {
    int count = 2; // right
}
=== b.cc
#include \"a.hpp\"
using namespace left;
using namespace right;
int read() { return count; }
",
    );
    p.check("a.hpp", "// left", &[("?b.cc", "return count")]);
    p.check("a.hpp", "// right", &[("?b.cc", "return count")]);
}

#[test]
fn cpp_header_overloads_called_from_cc() {
    let p = project(
        "=== api.h
void send(int x);
void send(const char* s);
=== app.cc
#include \"api.h\"
void send(int x) {}
void send(const char* s) {}
void run(int n, const char* msg) {
    send(1); // lit_int
    send(n); // var_int
    send(\"hi\"); // lit_str
    send(msg); // var_str
}
",
    );
    p.check(
        "api.h",
        "send(int",
        &[("app.cc", "// lit_int"), ("app.cc", "// var_int")],
    );
    p.check(
        "api.h",
        "send(const char*",
        &[("app.cc", "// lit_str"), ("app.cc", "// var_str")],
    );
}

#[test]
fn cpp_unnamed_namespace_type_is_private_to_file() {
    let p = project(
        "=== a.cc
namespace {
struct Helper {
    void work() {}
};
}
void a_use(Helper& h) { h.work(); }
=== b.cc
struct Helper;
void b_use(Helper* h);
",
    );
    p.check("a.cc", "struct Helper", &[("a.cc", "a_use")]);
}

#[test]
fn cpp_pointer_and_value_primitive_overloads() {
    let p = project(
        "=== ops.h
void f(int x);
void f(int* p);
=== ops.cc
#include \"ops.h\"
void f(int x) {}
void f(int* p) {}
void run(int x, int* p) {
    f(x); // val
    f(*p); // deref
    f(p); // ptr
    f(&x); // addr
}
",
    );
    p.check(
        "ops.h",
        "f(int x)",
        &[("ops.cc", "// val"), ("ops.cc", "// deref")],
    );
    p.check(
        "ops.h",
        "f(int* p)",
        &[("ops.cc", "// ptr"), ("ops.cc", "// addr")],
    );
}

#[test]
fn eval_depth_limit_never_becomes_exact_or_poisons_memo() {
    let mut src = String::from(
        "=== lib.rs
pub struct Target;
impl Target {
    pub fn ping(&self) {}
}
",
    );
    src.push_str("type T80 = Target;\n");
    for i in (0..80).rev() {
        src.push_str(&format!("type T{i} = T{};\n", i + 1));
    }
    src.push_str(
        "pub fn deep(x: T0) { x.ping(); } // deep
pub fn shallow(y: T75) { y.ping(); } // shallow
",
    );
    let p = project(&src);
    p.check(
        "lib.rs",
        "pub fn ping",
        &[("?lib.rs", "// deep"), ("lib.rs", "// shallow")],
    );
}

#[test]
fn cpp_diamond_includes_resolve_without_cutoff() {
    let mut files = String::from(
        "=== leaf.hpp
namespace n12 {
void target();
}
",
    );
    for i in (1..12).rev() {
        files.push_str(&format!(
            "=== a{i}.hpp
#include \"a{next}.hpp\"
#include \"b{next}.hpp\"
namespace n{i} {{
using namespace n{next};
}}
=== b{i}.hpp
#include \"a{next}.hpp\"
#include \"b{next}.hpp\"
namespace m{i} {{
using namespace n{next};
}}
",
            next = i + 1
        ));
    }
    files.push_str(
        "=== a12.hpp
#include \"leaf.hpp\"
=== b12.hpp
#include \"leaf.hpp\"
=== main.cc
#include \"a1.hpp\"
#include \"b1.hpp\"
using namespace n1;
void run() { target(); }
",
    );
    let p = project(&files);
    p.check("leaf.hpp", "void target", &[("main.cc", "target()")]);
}

#[test]
fn import_from_skipped_file_gives_guess_not_external() {
    let p = project(
        "=== gen.ts
// @generated
export function helper() {}
=== real.ts
export function helper() {}
=== app.ts
import { helper } from './gen'
helper()
",
    );
    p.check(
        "real.ts",
        "function helper",
        &[("?app.ts", "import"), ("?app.ts", "helper()")],
    );
}

#[test]
fn js_binary_expression_chain_does_not_skip_file() {
    let mut js = String::from(
        "=== lib.js
export function finish() {}
=== app.js
import { finish } from './lib'
function compute() {
",
    );
    for i in 0..80 {
        js.push_str(&format!("  const v{i} = {i};\n"));
    }
    js.push_str("  const sum = v0");
    for i in 1..400 {
        js.push_str(&format!(" + v{}", i % 80));
    }
    js.push_str(";\n  finish();\n  return sum;\n}\n");
    let p = project(&js);
    p.check(
        "lib.js",
        "function finish",
        &[("app.js", "import"), ("app.js", "finish()")],
    );
}

#[test]
fn rust_custom_deref_target_method() {
    let p = project(
        "=== Cargo.toml
[package]
name = \"demo\"
version = \"0.1.0\"
=== src/inner.rs
pub struct Inner;
impl Inner {
    pub fn flush(&self) {}
}
=== src/lib.rs
mod inner;
pub use inner::Inner;
use std::ops::Deref;
pub struct Guard(pub Inner);
impl Deref for Guard {
    type Target = Inner;
    fn deref(&self) -> &Self::Target { &self.0 }
}
pub fn run(g: &Guard) {
    g.flush();
}
",
    );
    p.check(
        "src/inner.rs",
        "pub fn flush",
        &[("src/lib.rs", "g.flush()")],
    );
}

#[test]
fn rust_blanket_trait_impl_method() {
    let p = project(
        "=== Cargo.toml
[package]
name = \"demo\"
version = \"0.1.0\"
=== src/traits.rs
pub trait Named {
    fn name(&self) -> &'static str;
}
pub trait Greet {
    fn greet(&self) -> &'static str { \"hi\" }
}
impl<T: Named> Greet for T {
    fn greet(&self) -> &'static str { // blanket
        self.name()
    }
}
=== src/lib.rs
mod traits;
use traits::{Greet, Named};
pub struct User;
impl Named for User {
    fn name(&self) -> &'static str { \"ada\" }
}
pub fn run(u: &User) -> &'static str {
    u.greet()
}
",
    );
    p.check(
        "src/traits.rs",
        "// blanket",
        &[("src/lib.rs", "u.greet()")],
    );
}

#[test]
fn go_named_map_composite_literal_constant_key() {
    let p = project(
        "=== keys.go
package cfg

const DefaultKey = \"timeout\"

type Settings map[string]int
=== init.go
package cfg

var Active Settings

func init() {
	Active = Settings{
		DefaultKey: 30,
	}
}
",
    );
    p.check(
        "keys.go",
        "const DefaultKey",
        &[("init.go", "DefaultKey: 30")],
    );
}

#[test]
fn java_enum_constant_body_method_override() {
    let p = project(
        "=== Op.java
public enum Op {
    PLUS {
        @Override
        public int apply(int x) { return x + 1; }
    },
    MINUS {
        @Override
        public int apply(int x) { return x - 1; }
    };
    public abstract int apply(int x);
}
=== Main.java
public class Main {
    int run() {
        int a = Op.PLUS.apply(1);
        int b = Op.MINUS.apply(2);
        return a + b;
    }
}
",
    );
    p.check("Op.java", "x + 1", &[("Main.java", "Op.PLUS.apply")]);
    p.check("Op.java", "x - 1", &[("Main.java", "Op.MINUS.apply")]);
}

#[test]
fn java_explicit_super_constructor_call() {
    let p = project(
        "=== Base.java
public class Base {
    public final int id;
    public Base(int id) { this.id = id; }
}
=== Child.java
public class Child extends Base {
    public Child(int id) {
        super(id);
    }
}
",
    );
    p.check("Base.java", "public Base", &[("Child.java", "super(id)")]);
}

#[test]
fn rust_iterator_enumerate_preserves_element_type() {
    let p = project(
        "=== Cargo.toml
[package]
name = \"demo\"
version = \"0.1.0\"
=== src/item.rs
pub struct Item;
impl Item {
    pub fn save(&self) {}
}
=== src/lib.rs
mod item;
use item::Item;
pub fn save_all(items: &[Item]) {
    for (_, it) in items.iter().enumerate() {
        it.save();
    }
}
",
    );
    p.check("src/item.rs", "pub fn save", &[("src/lib.rs", "it.save()")]);
}

#[test]
fn rust_macro_rules_dollar_crate_path() {
    let p = project(
        "=== Cargo.toml
[package]
name = \"demo\"
version = \"0.1.0\"
=== src/core.rs
pub fn emit() {}
=== src/macros.rs
#[macro_export]
macro_rules! trigger {
    () => {
        $crate::core::emit();
    };
}
=== src/lib.rs
pub mod core;
mod macros;
pub fn run() {
    crate::trigger!();
}
",
    );
    p.check(
        "src/core.rs",
        "pub fn emit",
        &[("src/macros.rs", "$crate::core::emit")],
    );
}

#[test]
fn go_package_level_new_function_shadows_builtin() {
    let p = project(
        "=== pool.go
package pool

type Pool struct {
    Size int
}

func new(n int) *Pool {
	return &Pool{Size: n}
}
=== pool_test.go
package pool

import \"testing\"

func TestNew(t *testing.T) {
	p := new(4)
	if p.Size != 4 {
		t.Fatal(p.Size)
	}
}
",
    );
    p.check("pool.go", "func new", &[("pool_test.go", "p := new(4)")]);
    p.check(
        "pool.go",
        "Size int",
        &[
            ("pool.go", "Size: n"),
            ("pool_test.go", "if p.Size"),
            ("pool_test.go", "t.Fatal"),
        ],
    );
}

#[test]
fn java_fully_qualified_class_name_disambiguates() {
    let p = project(
        "=== com/alpha/Item.java
package com.alpha;
public class Item {
    public void save() {}
}
=== com/beta/Item.java
package com.beta;
public class Item {
    public void save() {}
}
=== app/Main.java
package app;
import com.alpha.Item;
public class Main {
    void run(Item a, com.beta.Item b) {
        a.save();
        b.save();
    }
}
",
    );
    p.check(
        "com/beta/Item.java",
        "public void save",
        &[("app/Main.java", "b.save()")],
    );
    p.check(
        "com/alpha/Item.java",
        "public void save",
        &[("app/Main.java", "a.save()")],
    );
}

#[test]
fn java_stream_map_method_reference_preserves_type() {
    let p = project(
        "=== Order.java
public class Order {
    public void save() {}
}
=== User.java
public record User(Order order) {}
=== Main.java
import java.util.List;
public class Main {
    void run(List<User> users) {
        users.stream()
            .map(User::order)
            .forEach(o -> o.save());
    }
}
",
    );
    p.check(
        "Order.java",
        "public void save",
        &[("Main.java", "o.save()")],
    );
}

#[test]
fn java_static_wildcard_import_inherited_method() {
    let p = project(
        "=== com/acme/Base.java
package com.acme;
public class Base {
    public static String tag() { return \"v1\"; }
}
=== com/acme/Sub.java
package com.acme;
public class Sub extends Base {}
=== app/Main.java
package app;
import static com.acme.Sub.*;
public class Main {
    String run() {
        return tag();
    }
}
",
    );
    p.check(
        "com/acme/Base.java",
        "String tag",
        &[("app/Main.java", "return tag()")],
    );
}

#[test]
fn java_overload_subtype_and_bounded_generic() {
    let p = project(
        "=== Base.java
class Base {}
class Mid extends Base {}
class Sub extends Mid {}
class Other {}
=== Router.java
class Router {
    void send(Base b) {}
    void send(Other o) {}
}
=== Main.java
class Main {
    <T extends Mid> void forward(Router r, T item) {
        r.send(item);
    }
    void run(Router r) {
        var sub = new Sub();
        r.send(sub);
        r.send(new Other());
    }
}
",
    );
    p.check(
        "Router.java",
        "send(Base",
        &[("Main.java", "r.send(item)"), ("Main.java", "r.send(sub)")],
    );
    p.check(
        "Router.java",
        "send(Other",
        &[("Main.java", "r.send(new Other())")],
    );
}

#[test]
fn go_generic_struct_receiver_and_return() {
    let p = project(
        "=== box.go
package app

type Box[T any] struct {
	Val T
}

func (b *Box[T]) Get() T { return b.Val }
=== main.go
package app

type User struct{}
func (u *User) Save() {}

type Order struct{}
func (o *Order) Save() {}

func Run(b *Box[*User], o *Order) {
	b.Get().Save()
	o.Save()
}
",
    );
    p.check(
        "main.go",
        "(u *User) Save",
        &[("main.go", "b.Get().Save()")],
    );
    p.check("main.go", "(o *Order) Save", &[("main.go", "o.Save()")]);
}

#[test]
fn go_defined_function_type_across_modules() {
    let p = project(
        "=== core/go.mod
module example.com/core
=== core/user.go
package core

type User struct{}
func (u *User) Save() {}

type Repo struct{}
func (r *Repo) Load() *User { return &User{} }
=== app/go.mod
module example.com/app
require example.com/core v0.0.0
replace example.com/core => ../core
=== app/main.go
package main

import \"example.com/core\"

type Loader func() *core.User
type Holder struct{ Load Loader }
type Audit struct{}
func (Audit) Save() {}

func main() {
	var r core.Repo
	h := Holder{Load: r.Load}
	h.Load().Save()
	Audit{}.Save()
}
",
    );
    p.check(
        "core/user.go",
        "(u *User) Save",
        &[("app/main.go", "h.Load().Save()")],
    );
    p.check(
        "app/main.go",
        "(Audit) Save",
        &[("app/main.go", "Audit{}.Save()")],
    );
}

#[test]
fn less_common_extensions_are_read() {
    let p = project("=== view.pyw\ndef window(): pass\ndef run(): window()\n");
    for ext in ["c++", "h++", "inl", "tpp", "ixx", "cppm"] {
        let module = match ext {
            "ixx" | "cppm" => format!("export module m{ext};\nexport "),
            _ => String::new(),
        };
        let name = ext.replace('+', "x");
        p.write(
            &format!("src/{name}.{ext}"),
            format!("{module}int only_{name}() {{ return 1; }}\nint use_{name}() {{ return only_{name}(); }}\n"),
        );
    }
    p.write("src/cxx_test.c++", "TEST(Cxx, Works) { only_cxx(); }\n");
    let mut engine = p.engine();
    let map = engine.map(None, 2000).unwrap();
    assert!(map.contains("1 Python") && map.contains("7 C/C++"), "{map}");
    for name in [
        "window",
        "only_cxx",
        "only_hxx",
        "only_inl",
        "only_tpp",
        "only_ixx",
        "only_cppm",
    ] {
        let found = engine
            .find(
                name,
                mapout::FindOptions {
                    body: false,
                    guesses: true,
                    limit: 1000,
                },
            )
            .unwrap();
        assert!(found.contains("used 1x"), "{name}: {found}");
    }
    let pack = engine.find_pack(&["only_cxx".to_string()], 2000).unwrap();
    assert!(pack.contains("cxx_test.c++"), "{pack}");
}
