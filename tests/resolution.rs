//! Which definition a use belongs to, language by language.

mod common;
use common::project;

#[test]
fn same_method_name_goes_by_receiver_type() {
    let p = project(
        "=== a.py
class Cat:
    def speak(self): ...  # cat
class Dog:
    def speak(self): ...  # dog
def f(cat: Cat, other):
    cat.speak()  # one
    Dog().speak()  # two
    other.speak()  # three
",
    );
    p.check("a.py", "# cat", &[("a.py", "# one"), ("?a.py", "# three")]);
    p.check("a.py", "# dog", &[("a.py", "# two"), ("?a.py", "# three")]);
}

#[test]
fn common_names_on_unknown_values_are_never_exact() {
    let p = project(
        "=== a.py
class Store:
    def get(self): ...
    def run(self): ...
=== b.py
import requests
def f(x):
    x.get()
    x.run()
    requests.get('/')
    {}.get(1)
",
    );
    p.check("a.py", "def get", &[("?b.py", "x.get")]);
    p.check("a.py", "def run", &[("?b.py", "x.run")]);
}

#[test]
fn outside_names_do_not_match_ours() {
    let p = project(
        "=== path.py
def join(a): ...
=== a.py
from os.path import join
join('a', 'b')
=== b.ts
import { join } from 'node:path'
export function readFile() {}
join('a')
=== c.ts
import { readFile } from 'fs'
readFile('x')
",
    );
    p.check("path.py", "def join", &[]);
    p.check("b.ts", "function readFile", &[]);
}

#[test]
fn import_cycles_end() {
    let p = project(
        "=== a.py
from b import *
from b import thing
def one(): thing()
=== b.py
from a import *
from a import thing
def two(): one()
=== c.ts
export * from './d'
=== d.ts
export * from './c'
export function real() {}
=== e.ts
import { real, missing } from './c'
real(); missing()
",
    );
    p.check("a.py", "def one", &[("b.py", "def two")]);
    p.check(
        "d.ts",
        "function real",
        &[("e.ts", "import"), ("e.ts", "real();")],
    );
}

#[test]
fn python_reexports_and_aliases() {
    let p = project(
        "=== pkg/__init__.py
from .core import make as build
=== pkg/core.py
def make(): ...
=== app.py
import pkg
from pkg import build as b
import pkg.core as core
pkg.build()
b()
core.make()
",
    );
    p.check(
        "pkg/core.py",
        "def make",
        &[
            ("pkg/__init__.py", "from .core"),
            ("app.py", "from pkg"),
            ("app.py", "pkg.build()"),
            ("app.py", "b()"),
            ("app.py", "core.make()"),
        ]
        .map(|(f, m)| if m == "b()" { (f, "\u{0}") } else { (f, m) })
        .into_iter()
        .filter(|(_, m)| *m != "\u{0}")
        .chain([("app.py", "b()")])
        .collect::<Vec<_>>(),
    );
}

#[test]
fn python_star_import_follows_all() {
    let p = project(
        "=== lib.py
__all__ = ['_shown']
def _shown(): ...
def hidden(): ...
=== a.py
from lib import *
_shown()
hidden()
",
    );
    p.check(
        "lib.py",
        "def _shown",
        &[("lib.py", "__all__"), ("a.py", "_shown()")],
    );
    p.check("lib.py", "def hidden", &[]);
}

#[test]
fn python_walrus_in_comprehension_is_local_to_the_function() {
    let p = project(
        "=== a.py
class Item:
    def use(self): ...
def load() -> Item: ...
def f(rows):
    all_rows = [last for r in rows if (last := load())]
    last.use()
",
    );
    p.check("a.py", "def use", &[("a.py", "last.use()")]);
}

#[test]
fn python_overloads_decide_the_type() {
    let p = project(
        "=== a.py
from typing import overload
class A:
    def go(self): ...  # a
class B:
    def go(self): ...  # b
@overload
def pick(x: A) -> A: ...
@overload
def pick(x: B) -> B: ...
def pick(x) -> A | B: ...
pick(A()).go()
",
    );
    p.check("a.py", "# a", &[("a.py", "pick(A()).go()")]);
    p.check("a.py", "# b", &[]);
}

#[test]
fn python_annotations_in_quotes() {
    let p = project(
        "=== a.py
from typing import Literal
class Node:
    def next(self): ...
def f(x: 'dict[str, Node] | None', y: 'Literal[\"Node\"]'):
    x['a'].next()
",
    );
    p.check("a.py", "def next", &[("a.py", "x['a'].next()")]);
    p.check("a.py", "class Node", &[("a.py", "def f")]);
    let q = project(
        "=== a.py
class Node: ...
def f(y: 'Literal[\"Node\"]'): ...
",
    );
    q.check("a.py", "class Node", &[]);
}

#[test]
fn python_property_set_in_a_subclass() {
    let p = project(
        "=== a.py
class Base:
    @property
    def size(self): ...
class Child(Base):
    def __init__(self):
        self.size = 3
",
    );
    p.check("a.py", "def size", &[("a.py", "self.size = 3")]);
}

#[test]
fn python_mixin_super_may_reach_a_sibling() {
    let p = project(
        "=== a.py
class Loud:
    def save(self):
        super().save()
class Model:
    def save(self): ...  # model
class Post(Loud, Model): ...
",
    );
    p.check("a.py", "# model", &[("?a.py", "super().save()")]);
}

#[test]
fn python_local_imports_count() {
    let p = project(
        "=== lib.py
def fast(): ...
=== a.py
def f():
    try:
        from lib import fast
    except ImportError:
        fast = None
    fast()  # call
",
    );
    p.check(
        "lib.py",
        "def fast",
        &[("a.py", "from lib"), ("a.py", "# call")],
    );
}

#[test]
fn typescript_paths_and_barrels() {
    let p = project(
        "=== tsconfig.json
{ \"compilerOptions\": { \"baseUrl\": \".\", \"paths\": { \"@/*\": [\"src/*\"] } } }
=== src/user/index.ts
export { User as Account } from './model'
=== src/user/model.ts
export class User {
  rename(name: string) {}
}
=== src/app.ts
import { Account } from '@/user'
const a = new Account()
a.rename('x')
",
    );
    p.check(
        "src/user/model.ts",
        "class User",
        &[
            ("src/user/index.ts", "export"),
            ("src/app.ts", "import"),
            ("src/app.ts", "new Account"),
        ],
    );
    p.check(
        "src/user/model.ts",
        "rename(",
        &[("src/app.ts", "a.rename")],
    );
}

#[test]
fn typescript_interface_members_are_called_through_classes() {
    let p = project(
        "=== a.ts
export interface Store {
  read(): string // declared
}
class Disk implements Store {
  read() { return '' } // disk
}
new Disk().read() // direct
export function f(s: Store) {
  s.read() // through
}
const fake: Store = {
  read() { return 'x' }, // literal
}
",
    );
    p.check(
        "a.ts",
        "// declared",
        &[
            ("a.ts", "// direct"),
            ("a.ts", "// through"),
            ("a.ts", "// literal"),
        ],
    );
    p.check(
        "a.ts",
        "// disk",
        &[("a.ts", "// direct"), ("?a.ts", "// through")],
    );
}

#[test]
fn typescript_methods_of_a_literal_argument_are_their_own() {
    let p = project(
        "=== a.ts
export function stream() {
  return new ReadableStream({
    start(controller) { controller.close() },
    cancel() {},
  })
}
=== b.ts
import { stream } from './a'
stream()
",
    );
    p.check("a.ts", "start(", &[]);
    p.check("a.ts", "cancel(", &[]);
    p.check(
        "a.ts",
        "function stream",
        &[("b.ts", "import"), ("b.ts", "stream()")],
    );
}

#[test]
fn commonjs_exports_written_in_place() {
    let p = project(
        "=== lib.js
module.exports = {
  foo() {},
  bar: () => {},
}
=== a.js
const { foo } = require('./lib')
const lib = require('./lib')
foo()
lib.bar()
",
    );
    p.check("lib.js", "foo()", &[("a.js", "{ foo }"), ("a.js", "foo()")]);
    p.check("lib.js", "bar:", &[("a.js", "lib.bar()")]);
}

#[test]
fn typescript_call_signatures_one_after_another() {
    let p = project(
        "=== a.ts
export class App<T> {}
export interface Handler<T> {
  // one
  <A>(a: A): App<
    T
  >

  // two
  <B>(b: B): App< // second
    T
  >

  <C>(c: C): App<T> // third
}
",
    );
    p.check(
        "a.ts",
        "class App",
        &[
            ("a.ts", "<A>("),
            ("a.ts", "// second"),
            ("a.ts", "// third"),
        ],
    );
}

const GO: &str = "=== go.mod
module example.com/shop
=== store/store.go
package store

type Item struct{ Name string }

type Base struct{}

func (b *Base) Close() {}

type Store struct {
	Base
	items map[int]*Item
}

type Getter interface {
	Get(id int) *Item // contract
}

func New() *Store { return &Store{} }

func (s *Store) Get(id int) *Item { return s.items[id] }

func (i *Item) Label() string { return i.Name }
=== store/cache.go
package store

type Cache struct{ inner Getter }

func (c Cache) Load(id int) *Item { return c.inner.Get(id) }
=== main.go
package main

import db \"example.com/shop/store\"

func main() {
	s := db.New()
	s.Close()
	s.Get(1).Label() // chained
	for _, it := range []*db.Item{} {
		it.Label() // loop
	}
	New()
}

func New() {}
";

#[test]
fn go_packages_embedding_and_interfaces() {
    let p = project(GO);
    p.check("store/store.go", "func New", &[("main.go", "db.New()")]);
    p.check("store/store.go", "Close()", &[("main.go", "s.Close()")]);
    p.check(
        "store/store.go",
        "Label()",
        &[("main.go", "// chained"), ("main.go", "// loop")],
    );
    p.check(
        "store/store.go",
        "func (s *Store) Get",
        &[
            ("main.go", "// chained"),
            ("?store/cache.go", "c.inner.Get"),
        ],
    );
    p.check(
        "store/store.go",
        "// contract",
        &[("store/cache.go", "c.inner.Get")],
    );
}

#[test]
fn java_packages_overloads_and_fields() {
    let p = project(
        "=== src/com/acme/Repo.java
package com.acme;
import java.util.List;
public class Repo extends Base implements Finder {
    private int size;
    private List<Item> items;
    public Repo(int size) { this.size = size; }
    public Item find(int id) { return items.get(0); }
    public Item find(String name, boolean strict) { return find(1); } // second
    public int size() { return size; }
    public static Repo open() { return new Repo(3); }
}
=== src/com/acme/Base.java
package com.acme;
class Base {
    public void close() {}
}
=== src/com/acme/Finder.java
package com.acme;
public interface Finder {
    Item find(int id);
}
=== src/com/acme/Item.java
package com.acme;
public record Item(int id) {
    public String label() { return \"\"; }
}
=== src/app/Main.java
package app;
import com.acme.Finder;
import com.acme.Repo;
import static com.acme.Repo.open;
class Main {
    void run(Finder f) {
        Repo repo = open(); // static
        var item = repo.find(1); // first
        item.label();
        repo.find(\"x\", true).label(); // both
        repo.close();
        f.find(2); // interface
        repo.size();
    }
}
",
    );
    let (repo, main) = ("src/com/acme/Repo.java", "src/app/Main.java");
    p.check(
        repo,
        "find(int id)",
        &[
            (main, "// first"),
            (repo, "// second"),
            (&format!("?{main}"), "// interface"),
        ],
    );
    p.check(repo, "// second", &[(main, "// both")]);
    p.check(
        repo,
        "private int size",
        &[(repo, "this.size"), (repo, "int size()")],
    );
    p.check(repo, "int size()", &[(main, "repo.size()")]);
    p.check(
        repo,
        "Repo open()",
        &[(main, "import static"), (main, "// static")],
    );
    p.check(
        "src/com/acme/Item.java",
        "label()",
        &[(main, "item.label()"), (main, "// both")],
    );
    p.check(
        "src/com/acme/Base.java",
        "close()",
        &[(main, "repo.close()")],
    );
}

#[test]
fn rust_modules_traits_and_macros() {
    let p = project(
        "=== Cargo.toml
[package]
name = \"my-app\"
=== src/lib.rs
mod store;
pub use store::Store;
pub trait Shape {
    fn area(&self) -> f64; // declared
}
=== src/store/mod.rs
mod disk;
use super::Shape;
use self::disk::Disk;
#[derive(Default)]
pub struct Store { disk: Option<Disk> }
impl Store {
    pub fn new() -> Self { Self::default() }
    pub fn sync(&self) { if let Some(d) = &self.disk { d.flush() } }
}
impl Shape for Store { fn area(&self) -> f64 { 1.0 } } // store
pub fn total(shapes: &[Box<dyn Shape>]) -> f64 { shapes.iter().map(|s| s.area()).sum() }
=== src/store/disk.rs
pub struct Disk;
impl Disk { pub fn flush(&self) {} }
=== src/main.rs
use my_app::Store;
fn main() {
    let store = Store::new();
    store.sync();
    assert_eq!(store.area(), 1.0);
}
",
    );
    p.check(
        "src/store/disk.rs",
        "fn flush",
        &[("src/store/mod.rs", "fn sync")],
    );
    p.check(
        "src/store/mod.rs",
        "fn new",
        &[("src/main.rs", "Store::new")],
    );
    p.check(
        "src/store/mod.rs",
        "fn sync",
        &[("src/main.rs", "store.sync")],
    );
    p.check(
        "src/lib.rs",
        "// declared",
        &[("src/store/mod.rs", "fn total")],
    );
    p.check(
        "src/store/mod.rs",
        "// store",
        &[
            ("src/main.rs", "store.area"),
            ("?src/store/mod.rs", "fn total"),
        ],
    );
    p.check(
        "src/store/disk.rs",
        "struct Disk",
        &[
            ("src/store/disk.rs", "impl Disk"),
            ("src/store/mod.rs", "use self::disk"),
            ("src/store/mod.rs", "pub struct Store"),
        ],
    );
}

#[test]
fn c_headers_and_private_functions() {
    let p = project(
        "=== src/list.h
#ifdef __cplusplus
extern \"C\" {
#endif
typedef struct list {
  int size;
} list_t;
int list_len(const list_t *l);
#ifdef __cplusplus
}
#endif
=== src/list.c
#include \"list.h\"
static int helper(void) { return 0; }
int list_len(const list_t *l) { return l->size + helper(); }
=== src/main.c
#include \"list.h\"
static int helper(void) { return 1; }
int main(void) { list_t l; return list_len(&l) + helper(); }
",
    );
    p.check("src/list.c", "int list_len", &[("src/main.c", "int main")]);
    p.check("src/list.h", "int list_len", &[("src/main.c", "int main")]);
    p.check(
        "src/list.c",
        "int helper",
        &[("src/list.c", "int list_len")],
    );
    p.check("src/list.h", "int size", &[("src/list.c", "int list_len")]);
}

#[test]
fn cpp_namespaces_and_out_of_class_members() {
    let p = project(
        "=== shape.hpp
#include <memory>
namespace geo {
class Shape {
public:
  virtual double area() const; // declared
  void grow();
private:
  double size_;
};
std::unique_ptr<Shape> make();
}
=== shape.cpp
#include \"shape.hpp\"
namespace geo {
double Shape::area() const { return size_; }
void Shape::grow() { area(); }
std::unique_ptr<Shape> make() { return nullptr; }
}
=== main.cpp
#include \"shape.hpp\"
int main() {
  auto s = geo::make();
  s->area();
}
",
    );
    p.check(
        "shape.hpp",
        "// declared",
        &[("shape.cpp", "Shape::grow"), ("main.cpp", "s->area()")],
    );
    p.check("shape.cpp", "make()", &[("main.cpp", "geo::make()")]);
    p.check("shape.hpp", "size_", &[("shape.cpp", "Shape::area")]);
}

#[test]
fn java_argument_types() {
    let p = project(
        "=== S.java
class Order {}
class S {
 void send(String s){}
 void send(Order o){}
 void run(Order order) {
 send(order);
 send(\"ok\");
 }
}",
    );
    p.check("S.java", "send(Order", &[("S.java", "send(order)")]);
    p.check("S.java", "send(String", &[("S.java", "send(\"")]);
}

#[test]
fn cpp_argument_types() {
    let p = project(
        "=== s.cpp
struct Order {};
struct Note {};
struct S {
 void send(Note);
 void send(Order);
};
template<class T> void run(S s, Order order, T unknown) {
 s.send(order);
 s.send(unknown);
}",
    );
    p.check("s.cpp", "send(Note", &[("?s.cpp", "send(unknown)")]);
    p.check(
        "s.cpp",
        "send(Order",
        &[("s.cpp", "send(order)"), ("?s.cpp", "send(unknown)")],
    );
}

#[test]
fn go_external_tests() {
    let p = project(
        "=== go.mod
module demo
=== foo/a.go
package foo
func Run(){}
=== foo/a_test.go
package foo_test
func Run(){}
=== main.go
package main
import \"demo/foo\"
func main(){foo.Run()}
",
    );
    p.check("foo/a_test.go", "func Run", &[]);
    p.check("foo/a.go", "func Run", &[("main.go", "foo.Run")]);
}

#[test]
fn macro_tokens() {
    let p = project(
        r#"=== m.c
int arg;
int hidden;
struct Item {
 int count;
};
#define LOG(arg) printf("word hidden here", arg)
#define READ(x) ((x)->count + (x).count)
"#,
    );
    p.check("m.c", "int arg", &[]);
    p.check("m.c", "int hidden", &[]);
    p.check("m.c", "int count", &[("?m.c", "READ")]);
}

#[test]
fn rust_private_glob() {
    let p = project(
        "=== lib.rs
mod x {
 pub fn run(){}
}
mod a {
 use crate::x::run;
 mod child { fn ok(){super::run();} }
}
mod other {
 use crate::a::*;
 fn bad(){run();}
}
",
    );
    p.check(
        "lib.rs",
        "pub fn run",
        &[("lib.rs", "use crate::x"), ("lib.rs", "fn ok")],
    );
}

#[test]
fn local_namespace() {
    let p = project(
        "=== a.hpp
namespace n {
 inline void ping(){}
}
inline void one(){using namespace n; ping();}
template<class T> void two(T t){ping(t);}
=== a.cpp
#include \"a.hpp\"
template<class T> void three(T t){ping(t);}
",
    );
    p.check("a.hpp", "void ping", &[("a.hpp", "void one")]);
}

#[test]
fn cpp_factories() {
    let p = project(
        "=== a.cpp
#include <memory>
struct Foo {
 void bar(){}
};
void run(){
 auto p=std::make_unique<Foo>(); p->bar();
 auto q=std::make_shared<Foo>(); q->bar();
}",
    );
    p.check("a.cpp", "void bar", &[("a.cpp", "p->"), ("a.cpp", "q->")]);
}

#[test]
fn split_namespace() {
    let p = project(
        "=== a.h
namespace n {
 void ping();
}
=== a.cpp
#include \"a.h\"
namespace n {
 void run(){ping();}
}
",
    );
    p.check("a.h", "void ping", &[("a.cpp", "void run")]);
}

#[test]
fn rust_paths() {
    let p = project(
        r#"=== lib.rs
fn top(){}
mod a {
 pub mod b {
  pub fn run(){super::super::top();}
 }
}
use a::b::{self as c};
#[path = "real.rs"] mod m;
fn main(){m::go(); c::run();}
=== real.rs
pub fn go(){}
"#,
    );
    p.check("lib.rs", "fn top", &[("lib.rs", "fn run")]);
    p.check("real.rs", "fn go", &[("lib.rs", "fn main")]);
    p.check("lib.rs", "fn run", &[("lib.rs", "fn main")]);
}

#[test]
fn cpp_constructors() {
    let p = project(
        "=== a.cpp
struct Foo {
 Foo(int){}
};
void run(){
 auto p=new Foo(1);
 Foo f(2);
 auto g=Foo{3};
}",
    );
    p.check(
        "a.cpp",
        "Foo(int)",
        &[
            ("a.cpp", "new Foo"),
            ("a.cpp", "Foo f"),
            ("a.cpp", "Foo{3}"),
        ],
    );
}

#[test]
fn java_special_members() {
    let p = project(
        "=== Foo.java
enum Status {
 OK, BAD
}
class Foo {
 Foo(){}
 class Inner {
  Inner(){}
 }
 int test(Status s){ return switch(s){ case OK -> 1; default -> 0; }; }
 java.util.function.Supplier<Foo> f=Foo::new;
 void run(Foo outer){outer.new Inner();}
}",
    );
    p.check("Foo.java", "OK,", &[("Foo.java", "case OK")]);
    p.check("Foo.java", " Foo()", &[("Foo.java", "Foo::new")]);
    p.check("Foo.java", "  Inner()", &[("Foo.java", "outer.new")]);
}

#[test]
fn java_record_result() {
    let p = project(
        "=== Foo.java
record Holder(Foo value){}
class Foo {
 void save(){}
 void run(Holder h){h.value().save();}
}",
    );
    p.check("Foo.java", "void save", &[("Foo.java", "h.value")]);
}

#[test]
fn go_embedded_pointer() {
    let p = project(
        "=== a.go
package a
type Base struct{}
func (b *Base) Save(){}
type Child struct{
 *Base
}
func run(c Child){c.Base.Save()}
",
    );
    p.check("a.go", " *Base", &[("a.go", "c.Base")]);
    p.check("a.go", " Save()", &[("a.go", "c.Base")]);
}

#[test]
fn go_generic_result() {
    let p = project(
        "=== a.go
package a
type User struct{}
func (u User) Save(){}
func identity[T any](v T) T {return v}
func run(u User){
 identity(u).Save()
 identity[User](u).Save()
}
",
    );
    p.check(
        "a.go",
        " Save()",
        &[("a.go", "identity(u)"), ("a.go", "identity[User]")],
    );
}

#[test]
fn generic_receivers() {
    for (path, src) in [
        (
            "a.ts",
            "class User {\n save(){}\n}\nclass Box<T>{ get():T {throw 0;} }\nnew Box<User>().get().save();",
        ),
        (
            "A.java",
            "class User {\n void save(){}\n}\nclass Box<T>{ T get(){return null;} }\nclass A{void run(){new Box<User>().get().save();}}",
        ),
        (
            "a.cpp",
            "struct User {\n void save(){}\n};\ntemplate<class T> struct Box { T get(); };\nvoid run(Box<User> b){b.get().save();}",
        ),
        (
            "lib.rs",
            "struct User; impl User {\n fn save(&self){}\n}\nstruct Holder<T>(T); impl<T> Holder<T>{fn get(&self)->&T{&self.0}}\nfn run(b:Holder<User>){b.get().save();}",
        ),
    ] {
        let p = project(&format!("=== {path}\n{src}"));
        p.check(path, " save(", &[(path, ".save()")]);
    }
}

#[test]
fn rust_module_visibility_across_files() {
    let p = project(
        "=== Cargo.toml
[package]
name=\"shop\"
version=\"0.1.0\"
=== src/lib.rs
mod api;
mod model;
use api::*;
pub fn start(){load();}
=== src/model.rs
pub fn load(){}
pub fn secret(){}
=== src/api.rs
pub(crate) use crate::model::load;
use crate::model::secret;
mod child;
=== src/api/child.rs
fn run(){super::secret();super::super::start();}
=== tests/client.rs
use shop::*;
fn outside(){load();}
",
    );
    p.check(
        "src/model.rs",
        "fn load",
        &[("src/api.rs", "::load"), ("src/lib.rs", "fn start")],
    );
    p.check(
        "src/model.rs",
        "fn secret",
        &[("src/api.rs", "::secret"), ("src/api/child.rs", "fn run")],
    );
    p.check("src/lib.rs", "fn start", &[("src/api/child.rs", "fn run")]);
}

#[test]
fn split_namespace_overloads() {
    let p = project(
        "=== store.h
namespace store {
struct Order {};
void send(Order);
}
=== store.cpp
#include \"store.h\"
namespace store {
void send(int){}
void run(Order o){send(o);}
}
",
    );
    p.check("store.h", "void send", &[("store.cpp", "void run")]);
    p.check("store.cpp", "void send", &[]);
}

#[test]
fn go_package_alias_and_test_helpers() {
    let p = project(
        "=== go.mod
module demo
=== storage/store.go
package db
func Open(){}
=== storage/helper_test.go
package db
func Helper(){}
=== main.go
package main
import \"demo/storage\"
func main(){db.Open()}
=== other.go
package main
import db \"demo/storage\"
func test(){db.Helper()}
",
    );
    p.check("storage/store.go", "func Open", &[("main.go", "db.Open")]);
    p.check("storage/helper_test.go", "func Helper", &[]);
}

#[test]
fn java_overloaded_result() {
    let p = project(
        "=== Repo.java
class Repo {
 User get(int id){return new User();}
 Team get(String id){return new Team();}
}
=== User.java
class User {
 void save(){}
}
=== Team.java
class Team {
 void save(){}
}
=== App.java
class App {
 void run(Repo repo){repo.get(1).save();}
}",
    );
    p.check("Team.java", "void save", &[]);
    p.check("User.java", "void save", &[("App.java", "void run")]);
}

#[test]
fn rust_generic_impl_in_another_module() {
    let p = project(
        "=== Cargo.toml
[package]
name=\"demo\"
version=\"0.1.0\"
=== src/lib.rs
mod model;
mod methods;
use model::{Box, User};
pub fn run(b: Box<User>){b.get().save();}
=== src/model.rs
pub struct Box<T>(pub T);
pub struct User;
impl User {
 pub fn save(&self){}
}
=== src/methods.rs
use crate::model::Box;
impl<V> Box<V> {
 pub fn get(&self)->&V{&self.0}
}
",
    );
    p.check("src/model.rs", "fn save", &[("src/lib.rs", "fn run")]);
    p.check("src/methods.rs", "fn get", &[("src/lib.rs", "fn run")]);
}

#[test]
fn go_explicit_type_without_value() {
    let p = project(
        "=== go.mod
module demo
=== store/store.go
package store
func Zero[T any]() (result T) {return}
=== main.go
package main
import \"demo/store\"
type User struct{}
func (u User) Save(){}
func main(){store.Zero[User]().Save()}
",
    );
    p.check("main.go", " Save()", &[("main.go", "func main")]);
}

#[test]
fn cpp_header_constructor_and_method() {
    let p = project(
        "=== order.hpp
namespace sales {
struct Order {
 Order(int);
 void save();
};
}
=== order.cpp
#include \"order.hpp\"
namespace sales {
Order::Order(int) {}
void Order::save(){}
}
=== app.cpp
#include \"order.hpp\"
void run(){
 sales::Order order(1);
 order.save();
}
",
    );
    p.check("order.cpp", "Order::Order", &[("app.cpp", "order(1)")]);
    p.check("order.cpp", "Order::save", &[("app.cpp", "order.save")]);
}

#[test]
fn java_switch_field_and_enum() {
    let p = project(
        "=== Status.java
enum Status {
 OK, BAD
}
=== App.java
class App {
 static final int OK = 1;
 int test(int n){return switch(n){case OK -> 1;default -> 0;};}
 int test(Status s){return switch(s){case OK -> 1;default -> 0;};}
}",
    );
    p.check("Status.java", "OK,", &[("App.java", "test(Status")]);
    p.check("App.java", "final int OK", &[("App.java", "test(int")]);
}

#[test]
fn rust_standalone_module_tree() {
    let p = project(
        "=== lib.rs
mod api;
mod model;
use api::*;
fn run(){start();}
=== api.rs
pub(crate) use crate::model::start;
=== model.rs
pub fn start(){}
",
    );
    p.check(
        "model.rs",
        "fn start",
        &[("api.rs", "::start"), ("lib.rs", "fn run")],
    );
}

#[test]
fn go_internal_test_helpers() {
    let p = project(
        "=== a_test.go
package demo
func helper(){}
=== b_test.go
package demo
func run(){helper()}
",
    );
    p.check("a_test.go", "func helper", &[("b_test.go", "func run")]);
}

#[test]
fn qualified_template_receiver() {
    let p = project(
        "=== box.hpp
namespace data {
template<class T> struct Box { T get(); };
}
=== main.cpp
#include \"box.hpp\"
struct User {
 void save(){}
};
void run(data::Box<User> b){b.get().save();}
",
    );
    p.check("main.cpp", "void save", &[("main.cpp", "void run")]);
}

#[test]
fn overload_tie_does_not_certify_return() {
    let p = project(
        "=== app.cpp
struct A {
 void save(){}
};
struct B {
 void save(){}
};
A load(int);
B load(bool);
template<class T> void run(T key){load(key).save();}
",
    );
    p.check("app.cpp", "A load", &[("?app.cpp", "void run")]);
    p.check("app.cpp", "B load", &[("?app.cpp", "void run")]);
    p.check("app.cpp", "void save", &[("?app.cpp", "void run")]);
}

#[test]
fn cpp_overload_same_erased_shape() {
    let p = project(
        "=== app.cpp
struct Job {};
void send(Job);
void send(Job*);
template<class T> void run(T arg){send(arg);}
",
    );
    p.check("app.cpp", "send(Job)", &[("?app.cpp", "void run")]);
}

#[test]
fn generic_bases_and_callable_interfaces() {
    let p = project(
        "=== a.ts
class User {
 save(){}
}
interface Factory<T> { (): User; }
function use(factory: Factory<number>) { factory().save(); }
=== Test.java
class Parent<T> {
 void save(){}
}
class Child extends Parent<String> {
 void run(){save();}
}
",
    );
    p.check("a.ts", " save()", &[("a.ts", "factory().save")]);
    p.check("Test.java", "void save", &[("Test.java", "void run")]);
}

#[test]
fn record_component_field_access() {
    let p = project(
        "=== Test.java
class User {
 void save(){}
}
record Holder(User user){
 void run(){user.save();}
}
",
    );
    p.check("Test.java", "void save", &[("Test.java", "void run")]);
}

#[test]
fn macro_named_receivers() {
    let p = project(
        "=== count.c
struct Data {
 int size;
};
struct Data data;
#define SIZE() (data.size)
#define COMMENT(x) ((x) /* size */ + SIZE())
",
    );
    p.check("count.c", "int size", &[("count.c", "data.size")]);
}

#[test]
fn go_qualified_identity() {
    let p = project(
        "=== go.mod
module shop
=== lib/lib.go
package lib
func Identity[T any](v T) T{return v}
=== main.go
package main
import \"shop/lib\"
type Order struct{}
func (Order) Save(){}
func run(o Order){lib.Identity[Order](o).Save()}
",
    );
    p.check("main.go", " Save()", &[("main.go", "func run")]);
    p.check("lib/lib.go", "func Identity", &[("main.go", "func run")]);
}

#[test]
fn cpp_standard_string_overload() {
    let p = project(
        "=== send.cpp
#include <string>
struct Order {};
void send(const std::string&);
void send(const Order&);
void run(const std::string& text){send(text);}
",
    );
    p.check("send.cpp", "send(const Order", &[]);
    p.check("send.cpp", "send(const std", &[("send.cpp", "void run")]);
}

#[test]
fn real_cpp_exports() -> anyhow::Result<()> {
    for head in [
        "class EXPORT_MACRO",
        "struct API",
        "class ATTR(x(y))",
        "class [[nodiscard]] API",
        "class alignas(16) API",
        "struct __attribute__((aligned(8))) API",
        "class __declspec(dllexport) API",
    ] {
        let p = project(&format!(
            "=== a.hpp
struct Base {{}};
{head} Box final : public Base {{
public:
 void ping();
}};
=== b.cc
#include \"a.hpp\"
void f(Box& b) {{ b.ping(); }}
"
        ));
        p.check("a.hpp", "void ping", &[("b.cc", "b.ping")]);
        p.check("a.hpp", "struct Base", &[("a.hpp", "Box final")]);
        let e = p.engine();
        let d = e
            .definition_at("a.hpp", 2)
            .ok_or_else(|| anyhow::anyhow!("missing definition"))?;
        assert_eq!(e.graph().name(d), "Box");
        assert!(e.graph().def(d).signature.contains(head));
    }
    Ok(())
}

#[test]
fn real_cpp_annotations() {
    let p = project(
        "=== a.hpp
BEGIN_NAMESPACE
namespace lib {
struct Mutex {};
struct Lock {
 Q_OBJECT
 Mutex* mu_;
 explicit Lock(Mutex* m) EXCLUSIVE_LOCK_FUNCTION(m) : mu_(m) {}
 void Take() ACQUIRE(mu_);
 int x GUARDED_BY(mu_);
};
void f(Lock& l) { l.Take(); ++l.x; }
}
",
    );
    p.check("a.hpp", "void Take", &[("a.hpp", "l.Take")]);
    p.check("a.hpp", "int x", &[("a.hpp", "++l.x")]);
    p.check("a.hpp", "Mutex* mu_", &[("a.hpp", "mu_(m)")]);
}

#[test]
fn real_cpp_forward() -> anyhow::Result<()> {
    let p = project(
        "=== a.h
namespace a {
class Item;
struct Host {
 friend class Item;
};
struct Missing;
}
=== b.cc
#include \"a.h\"
a::Item* item;
a::Missing* other;
=== c.cc
namespace a {
struct Item {};
}
namespace b {
class Item {};
}
",
    );
    for (file, mark) in [
        ("a.h", "class Item;"),
        ("a.h", "friend"),
        ("c.cc", "struct Item"),
    ] {
        p.check(file, mark, &[("b.cc", "* item")]);
    }
    p.check("c.cc", "class Item", &[]);
    p.check("a.h", "struct Missing", &[("b.cc", "* other")]);
    let found = p.engine().find_json(&["a.Item".into()])?;
    assert_eq!(found["symbol"]["path"], "c.cc");
    assert!(found.get("others").is_none());
    Ok(())
}

#[test]
fn real_c_typedef() -> anyhow::Result<()> {
    for name in ["tag", "Name"] {
        let p = project(&format!(
            "=== a.c
typedef struct tag {{
 int field;
}} {name};
struct tag *x;
{name} y;
"
        ));
        let found = p.engine().find_json(&["a.c:3".into()])?;
        assert_eq!(found["symbol"]["name"], name);
        for mark in ["typedef", "} "] {
            p.check("a.c", mark, &[("a.c", "*x"), ("a.c", " y;")]);
        }
    }
    Ok(())
}

#[test]
fn real_cpp_method() {
    let p = project(
        "=== db.h
#include <memory>
struct DB {
 int Get();
 static int Open();
};
struct Holder {
 DB* db;
 int read() { return db->Get(); }
};
=== db.cc
#include \"db.h\"
int DB::Get() { return this->Get(); }
int DB::Open() { return 0; }
=== use.cc
#include \"db.h\"
void f(DB* p, DB& r, std::unique_ptr<DB>& s) {
 p->Get();
 r.Get();
 s->Get();
 DB::Open();
}
",
    );
    for (file, mark) in [("db.h", "int Get"), ("db.cc", "DB::Get")] {
        p.check(
            file,
            mark,
            &[
                ("db.h", "db->Get"),
                ("db.cc", "this->Get"),
                ("use.cc", "p->Get"),
                ("use.cc", "r.Get"),
                ("use.cc", "s->Get"),
            ],
        );
    }
    p.check("db.cc", "DB::Open", &[("use.cc", "DB::Open")]);
}

#[test]
fn real_cpp_virtual() -> anyhow::Result<()> {
    let p = project(
        "=== a.hpp
struct Base {
 virtual void Run() = 0;
 void Hide();
};
struct Derived : Base {
 void Run() override;
 void Hide(); // hidden
};
=== b.cc
#include \"a.hpp\"
void f(Base* b) { b->Run(); b->Hide(); }
",
    );
    p.check("a.hpp", "virtual", &[("b.cc", "b->Run")]);
    p.check("a.hpp", "override", &[("?b.cc", "b->Run")]);
    let mut e = p.engine();
    assert!(
        e.references("a.hpp", 6)?
            .first()
            .is_some_and(|edge| edge.through.is_some())
    );
    p.check("a.hpp", "hidden", &[]);
    Ok(())
}

#[test]
fn real_cpp_test_blocks() -> anyhow::Result<()> {
    let p = project(
        "=== a.cc
void work();
struct Fixture {
 void setup();
};
TEST_F(Fixture, Works) {
 setup(); // fixture
 work(); // first call
}
TEST(Suite, Other) {
 work(); // second
}
",
    );
    p.check("a.cc", "void setup", &[("a.cc", "fixture")]);
    p.check(
        "a.cc",
        "void work",
        &[("a.cc", "first call"), ("a.cc", "second")],
    );
    let e = p.engine();
    for line in [5, 9] {
        let d = e
            .definition_at("a.cc", line)
            .ok_or_else(|| anyhow::anyhow!("missing definition"))?;
        assert_eq!(e.graph().def(d).kind, mapout::facts::Kind::Test);
    }
    Ok(())
}

#[test]
fn real_cpp_enum_scope() {
    let p = project(
        "=== a.hpp
namespace ns {
enum class Color {
 Red,
 Pink = Red
};
}
=== b.cc
#include \"a.hpp\"
namespace ns {
auto color = Color::Red;
}
",
    );
    p.check("a.hpp", " Red,", &[("a.hpp", "Pink"), ("b.cc", "color =")]);
}

#[test]
fn real_cpp_ambiguous_imports() {
    let p = project(
        "=== a.hpp
namespace left {
struct Node {};
}
namespace right {
class Node {};
}
=== b.cc
#include \"a.hpp\"
using namespace left;
using namespace right;
Node* ambiguous;
left::Node* known;
",
    );
    p.check(
        "a.hpp",
        "struct Node",
        &[("?b.cc", "ambiguous"), ("b.cc", "known")],
    );
    p.check("a.hpp", "class Node", &[("?b.cc", "ambiguous")]);
}

#[test]
fn real_cpp_preserve_uppercase() {
    let p = project(
        "=== a.hpp
struct DB {
 static int GET();
 int ID;
 void SET(int);
};
int f(DB& db) { db.SET(db.ID); return DB::GET(); }
",
    );
    for mark in ["int GET", "int ID", "void SET"] {
        p.check("a.hpp", mark, &[("a.hpp", "int f")]);
    }
}

#[test]
fn real_cpp_nested_template() {
    let p = project(
        "=== a.hpp
namespace lib {
template<class T> struct Box {
 struct Inner {
  void run();
 };
 void save();
};
using IntBox = Box<int>;
}
=== a.cc
#include \"a.hpp\"
namespace lib {
template<class T> void Box<T>::save() {}
template<class T> void Box<T>::Inner::run() {}
}
=== b.cc
#include \"a.hpp\"
void f(lib::IntBox& b, lib::IntBox::Inner& i) {
 b.save();
 i.run();
}
",
    );
    p.check("a.cc", "::save", &[("b.cc", "b.save")]);
    p.check("a.cc", "::run", &[("b.cc", "i.run")]);
}

#[test]
fn real_cpp_call_operator() {
    let p = project(
        "=== a.hpp
struct Task {
 int operator()(int) const;
};
=== b.cc
#include \"a.hpp\"
int f(Task& task) { return task(1); }
",
    );
    p.check("a.hpp", "operator", &[("b.cc", "task(1)")]);
}

#[test]
fn real_cpp_reopened_namespace() {
    let p = project(
        "=== a.hpp
namespace lib {
struct Store {
 void load();
};
}
=== b.cc
#include \"a.hpp\"
namespace lib { void helper() {} }
void f(lib::Store& s) { s.load(); }
",
    );
    p.check("a.hpp", "void load", &[("b.cc", "s.load")]);
}

#[test]
fn real_cpp_conditional_macro_call() {
    let p = project(
        "=== a.cc
void LOG();
void f(bool ok) { if (ok) LOG(); }
class EXPORT(api) DB {
public:
 void use();
};
void g(DB& d) { d.use(); }
",
    );
    p.check("a.cc", "void LOG", &[("a.cc", "if (ok)")]);
    p.check("a.cc", "void use", &[("a.cc", "d.use")]);
}

#[test]
fn real_cpp_implicit_override() {
    let p = project(
        "=== a.hpp
struct Base {
 virtual void go();
};
struct Middle : Base {
 void go(); // implicit
};
struct Child : Middle {
 void go(); // child
};
void f(Middle& m) { m.go(); }
",
    );
    p.check("a.hpp", "// child", &[("?a.hpp", "m.go")]);
}

#[test]
fn real_c_forward_typedef() {
    let p = project(
        "=== a.h
typedef struct Node Node;
=== b.c
#include \"a.h\"
struct Node {
 int size;
};
int f(Node* n) { return n->size; }
",
    );
    p.check("b.c", "struct Node", &[("b.c", "Node* n")]);
    p.check("b.c", "int size", &[("b.c", "n->size")]);
}

#[test]
fn real_c_opaque_handle() {
    let p = project(
        "=== a.h
typedef struct handle Handle;
=== b.c
struct handle {
 int size;
};
=== use.c
#include \"a.h\"
Handle* create(void);
",
    );
    for (file, mark) in [("a.h", "typedef"), ("b.c", "struct handle")] {
        p.check(file, mark, &[("use.c", "create")]);
    }
}

#[test]
fn real_cpp_ambiguous_members() {
    let p = project(
        "=== a.hpp
namespace left {
struct Node {
 void visit(); // left
};
}
namespace right {
struct Node {
 void visit(); // right
};
}
=== b.cc
#include \"a.hpp\"
using namespace left;
using namespace right;
void f(Node* n) { n->visit(); }
",
    );
    for mark in ["// left", "// right"] {
        p.check("a.hpp", mark, &[("?b.cc", "n->visit")]);
    }
}

#[test]
fn real_cpp_chained_annotations() {
    let p = project(
        "=== a.hpp
struct Guard {
 int get() const REQUIRES(mu) EXCLUDES(other);
 void set() noexcept EXCLUDES(other);
};
void f(Guard& g) { g.get(); g.set(); }
",
    );
    p.check("a.hpp", "int get", &[("a.hpp", "g.get")]);
    p.check("a.hpp", "void set", &[("a.hpp", "g.set")]);
}

#[test]
fn real_cpp_ambiguous_functions() {
    let p = project(
        "=== a.hpp
namespace left {
 void act(); // left
}
namespace right {
 void act(); // right
}
=== b.cc
#include \"a.hpp\"
using namespace left;
using namespace right;
void f() { act(); }
",
    );
    for mark in ["// left", "// right"] {
        p.check("a.hpp", mark, &[("?b.cc", "act()")]);
    }
}

#[test]
fn a_rust_call_never_means_a_module() {
    let p = project(
        "=== Cargo.toml
[package]
name = \"app\"
=== src/lib.rs
mod paint;
pub fn paint() -> Brush { Brush }
pub struct Brush;
impl Brush { pub fn dip(&self) {} }
fn first() { paint().dip(); }
fn second() { paint::inner(); }
mod made;
fn third() { made(); }
=== src/paint.rs
pub fn inner() {}
=== src/made.rs
",
    );
    p.check("src/lib.rs", "mod paint", &[("src/lib.rs", "paint::inner")]);
    p.check(
        "src/lib.rs",
        "pub fn paint",
        &[("src/lib.rs", "paint().dip")],
    );
    p.check("src/lib.rs", "pub fn dip", &[("src/lib.rs", "paint().dip")]);
    p.check("src/lib.rs", "mod made", &[]);
}

#[test]
fn rust_paths_can_start_with_the_name_of_a_crate() {
    let p = project(
        "=== one/Cargo.toml
[package]
name = \"my-one\"
=== one/src/lib.rs
pub mod style;
pub use style::brush as tool;
pub fn paint() {}
=== one/src/style.rs
pub fn paint() {}
pub fn brush() {}
pub struct Pen;
impl Pen { pub fn draw(&self) {} }
pub mod deep { pub fn paint() {} }
=== two/Cargo.toml
[package]
name = \"two\"
=== two/src/main.rs
fn paint() {}
fn main() {}
",
    );
    let mut engine = p.engine();
    let options = mapout::FindOptions {
        body: false,
        guesses: false,
        limit: 800,
    };
    for (name, place) in [
        ("my_one::paint", "paint  one/src/lib.rs:3\n"),
        ("my_one::style::paint", "paint  one/src/style.rs:1\n"),
        (
            "my_one::style::deep::paint",
            "deep.paint  one/src/style.rs:5\n",
        ),
        ("my_one::style::Pen::draw", "Pen.draw  one/src/style.rs:4\n"),
        ("my_one::tool", "brush  one/src/style.rs:2\n"),
        ("two::paint", "paint  two/src/main.rs:1\n"),
    ] {
        let answer = engine.find(name, options).unwrap();
        assert!(answer.starts_with(place), "{name}: {answer}");
        assert_eq!(answer.matches("fn ").count(), 1, "{name}: {answer}");
    }
    for name in ["my_one::missing", "other::paint", "my_one"] {
        assert!(engine.find(name, options).is_err(), "{name}");
    }
}
