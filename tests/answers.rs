//! What `map`, `find` and `impact` print, and how much of it.

mod common;
use common::{Project, project};
use mapout::FindOptions;
use mapout::render::tokens;

fn find(p: &Project, name: &str, limit: usize) -> String {
    let options = FindOptions {
        body: false,
        guesses: false,
        limit,
    };
    p.engine().find(name, options).expect("find")
}

fn impact(p: &Project) -> String {
    p.engine().impact(None, None, 800).expect("impact")
}

/// Many callers, many guesses and several symbols of one name.
fn busy() -> Project {
    let p = project(
        "=== src/store.py
class Base:
    def get(self, key): ...
class Store(Base):
    def get(self, key, default=None):
        return self.load(key)
    def load(self, key): ...
def make() -> Store: ...
=== src/other.py
class Other:
    def get(self): ...
=== vendor.min.js
",
    );
    p.write("vendor.min.js", "var get=1;".repeat(2000));
    for i in 0..60 {
        let uses = "    make().get(1)\n    x.get(2)\n".repeat(4);
        let text = format!("from store import make\n\ndef caller_{i}(x):\n{uses}");
        p.write(&format!("src/user_{i}.py"), &text);
        p.write(&format!("tests/test_{i}.py"), text);
    }
    p
}

#[test]
fn answers_stay_within_the_limit() {
    let p = busy();
    p.git(&["init", "-q"]);
    p.write("src/ünï cödé.py", "def ünïcödé(): ...\n");
    let mut engine = p.engine();
    for limit in [50, 200, 600, 2000] {
        let mut answers = vec![
            engine.map(None, limit).expect("map"),
            engine.map(Some("src/store.py"), limit).expect("outline"),
            engine.impact(Some("make"), None, limit).expect("impact"),
            engine.impact(None, None, limit).expect("changes"),
        ];
        for (body, guesses) in [(false, false), (true, false), (false, true)] {
            for name in ["Store.get", "get", "make", "ünïcödé"] {
                let options = FindOptions {
                    body,
                    guesses,
                    limit,
                };
                answers.push(engine.find(name, options).expect("find"));
            }
        }
        for answer in answers {
            assert!(tokens(&answer) <= limit, "over {limit}:\n{answer}");
            assert!(!answer.trim().is_empty());
        }
    }
}

#[test]
fn what_is_left_out_is_counted() {
    let p = busy();
    let answer = find(&p, "make", 200);
    // 60 files in src and 60 in tests, each with an import and four calls.
    assert!(answer.contains("used 600x in 120 files"), "{answer}");
    let mut shown = 0;
    let mut files = 0;
    for line in answer
        .lines()
        .filter(|l| l.contains("/user_") || l.contains("/test_"))
    {
        files += 1;
        let (_, uses) = line.split_once(": ").expect("uses");
        shown += 1 + uses.matches([',', ';']).count();
    }
    let left = format!("+{} uses, {} more files", 600 - shown, 120 - files);
    assert!(answer.contains(&left), "{left} not in:\n{answer}");
}

#[test]
fn answers_are_the_same_each_time() {
    let p = busy();
    let (a, b) = (&mut p.engine(), &mut p.engine());
    assert_eq!(a.map(None, 600).unwrap(), b.map(None, 600).unwrap());
    assert_eq!(find(&p, "get", 600), find(&p, "get", 600));
}

#[test]
fn guesses_are_one_line_unless_asked_for() {
    let p = busy();
    let answer = find(&p, "Store.get", 600);
    let guesses: Vec<&str> = answer
        .lines()
        .filter(|l| l.contains("by name only"))
        .collect();
    assert_eq!(guesses.len(), 1, "{answer}");
    assert!(
        guesses[0].starts_with("+480 by name only, nearest src/"),
        "{answer}"
    );
    assert!(!answer.contains('?'), "{answer}");
    let options = FindOptions {
        body: false,
        guesses: true,
        limit: 2000,
    };
    let answer = p.engine().find("Store.get", options).unwrap();
    assert!(answer.contains("\n?src/user_0.py:"), "{answer}");
}

#[test]
fn names_can_be_written_in_several_ways() {
    let p = busy();
    let line = p.line("src/store.py", "default=None");
    let wanted = format!("Store.get  src/store.py:{line}-{}", line + 1);
    for name in [
        "Store.get".to_string(),
        "Store::get".to_string(),
        "Store.get()".to_string(),
        "store.Store.get".to_string(),
        "src/store.py:Store.get".to_string(),
        format!("src/store.py:{line}"),
        format!("./src/store.py:{}", line + 1),
        format!("{}/src/store.py:{line}", p.engine().root().display()),
    ] {
        let answer = find(&p, &name, 600);
        assert!(answer.starts_with(&wanted), "{name}: {answer}");
    }
}

#[test]
fn unknown_names_suggest_close_ones() {
    let p = busy();
    let options = FindOptions {
        body: false,
        guesses: false,
        limit: 600,
    };
    let error = |name: &str| p.engine().find(name, options).unwrap_err().to_string();
    let message = error("mkae");
    assert!(message.contains("close: make src/store.py:7"), "{message}");
    assert!(error("caller").matches("src/user_").count() <= 6);
    assert!(error("zzzzzz").contains("no symbol named `zzzzzz`"));
    let message = error("vendor.min.js:3");
    assert!(message.contains("no symbol"), "{message}");
}

#[test]
fn skipped_files_are_mentioned() {
    let p = busy();
    let map = p.engine().map(None, 1200).unwrap();
    assert!(map.contains("not indexed: 1 minified"), "{map}");
    p.write("vendor.min.js", "var lonely=1;".repeat(2000));
    p.write("src/lonely.py", "def lonely(): ...\n");
    let answer = find(&p, "lonely", 600);
    assert!(
        answer.contains("not indexed: vendor.min.js (minified)"),
        "{answer}"
    );
}

#[test]
fn the_main_symbol_comes_first_and_others_stay_short() {
    let p = project(
        "=== src/util.py\ndef echo(text): ...\n=== tests/test_a.py\ndef test_x():\n    def echo(): ...\n    echo()\n",
    );
    for i in 0..12 {
        p.write(
            &format!("examples/e{i}.py"),
            "from util import echo\necho(1)\n",
        );
        p.write(&format!("src/s{i}.py"), "from util import echo\necho(1)\n");
    }
    let answer = find(&p, "echo", 600);
    assert!(answer.starts_with("echo  src/util.py:1\n"), "{answer}");
    let other = "other: test_x.echo tests/test_a.py:2, 1 use\n";
    assert!(answer.ends_with(other), "{answer}");
    let (source, examples) = (answer.find("src/s9"), answer.find("examples/e0"));
    assert!(source < examples && source.is_some(), "{answer}");
}

#[test]
fn long_signatures_are_whole_in_find() {
    let names: Vec<String> = (0..40).map(|i| format!("parameter_{i}: int")).collect();
    let p = project(&format!(
        "=== a.py\ndef long(\n    {},\n) -> int:\n    return 1\n",
        names.join(",\n    ")
    ));
    let whole = format!("def long({}) -> int\n", names.join(", "));
    assert!(find(&p, "long", 600).contains(&whole));
    let map = p.engine().map(None, 600).unwrap();
    assert!(!map.contains("parameter_39"), "{map}");
}

fn repo() -> Project {
    let p = project(
        "=== src/store.py
class Store:
    def get(self, key):
        return self.load(key)

    def load(self, key):
        return key

def gone():
    return 1

def before(a):
    x = a + 1
    return x
=== src/api.py
from store import Store, gone, before

def handler():
    gone()
    before(1)
    return Store().get(1)

def main():
    handler()
=== tests/test_api.py
from api import handler

def test_handler():
    assert handler()
",
    );
    p.git(&["init", "-q"]);
    p.commit();
    p
}

#[test]
fn impact_tells_kinds_of_change_apart() {
    let p = repo();
    assert_eq!(impact(&p), "uncommitted changes: none\n");
    let text = p.read("src/store.py");
    let text = text
        .replace("get(self, key)", "get(self, key, strict=False)")
        .replace("return key", "return key + 1")
        .replace("def gone():\n    return 1\n", "")
        .replace("before", "after");
    p.write("src/store.py", text + "\ndef fresh(): ...\n");
    p.write("notes.md", "text");
    let answer = impact(&p);
    for part in [
        "uncommitted changes: 2 files, 5 symbols\n",
        "removed gone from src/store.py\n still named in src/api.py: 4 handler\n",
        "signature changed: Store.get src/store.py:2\n was def get(self, key)\n now def get(self, key, strict=False)\n used in src/api.py: 6 handler\n",
        "renamed before to after src/store.py:9\n still named in src/api.py: 5 handler\n",
        "body changed: Store.load src/store.py:5\n used in src/store.py: 3 Store.get\n",
        "added src/store.py: fresh:13\n",
        "reached through those:\nsrc/api.py: 9 main\n",
        "tests:\ntests/test_api.py: 4 test_handler\n",
        "other files: notes.md\n",
    ] {
        assert!(answer.contains(part), "no {part:?} in:\n{answer}");
    }
}

#[test]
fn impact_sees_staged_deleted_and_renamed_files() {
    let p = repo();
    p.git(&["mv", "src/store.py", "src/shop.py"]);
    let answer = impact(&p);
    assert!(
        answer.contains("src/shop.py (was src/store.py)"),
        "{answer}"
    );
    p.git(&["reset", "-q", "--hard"]);
    std::fs::remove_file(p.root().join("src/store.py")).unwrap();
    let answer = impact(&p);
    assert!(
        answer.contains("removed Store from src/store.py"),
        "{answer}"
    );
    assert!(
        answer.contains("removed gone from src/store.py"),
        "{answer}"
    );
}

#[test]
fn impact_compares_with_where_the_branch_began() {
    let p = repo();
    p.git(&["branch", "start"]);
    p.git(&["checkout", "-q", "-b", "work"]);
    p.write("src/mine.py", "def mine(): ...\n");
    p.commit();
    p.git(&["checkout", "-q", "start"]);
    p.write("src/theirs.py", "def theirs(): ...\n");
    p.commit();
    p.git(&["checkout", "-q", "work"]);
    let answer = p.engine().impact(None, Some("start"), 800).unwrap();
    assert!(
        answer.contains("mine") && !answer.contains("theirs"),
        "{answer}"
    );
    for bad in ["--output=stolen", "-x", "no-such-ref"] {
        assert!(p.engine().impact(None, Some(bad), 800).is_err());
    }
    assert!(!p.root().join("stolen").exists());
}

// Windows allows no such names.
#[cfg(unix)]
#[test]
fn impact_works_before_the_first_commit_and_with_odd_paths() {
    let p = project("=== src/a b.py\ndef one(): ...\n");
    p.git(&["init", "-q"]);
    p.write("src/it's \"new\"\nline.py", "def two(): ...\n");
    let answer = impact(&p);
    assert!(answer.starts_with("no commits yet"), "{answer}");
    assert!(answer.contains("src/a b.py: one:1"), "{answer}");
    assert!(
        answer.contains("two:1") && !answer.contains("\nline.py"),
        "{answer}"
    );
}

#[test]
fn impact_of_a_name_follows_only_certain_uses() {
    let p = project(
        "=== a.py
class A:
    def run(self): ...
def sure(): A().run()
def outer(): sure()
def maybe(x): x.run()
def beyond(): maybe(1)
",
    );
    let answer = p.engine().impact(Some("A.run"), None, 800).unwrap();
    assert!(answer.contains("a.py: 3 sure\n"), "{answer}");
    assert!(answer.contains("a.py: 4 outer\n"), "{answer}");
    assert!(answer.contains("+1 use uncertain"), "{answer}");
    assert!(
        !answer.contains("beyond") && !answer.contains("maybe"),
        "{answer}"
    );
}

#[test]
fn copied_code_does_not_lead_the_map() {
    let p = project(
        "=== lib/vendor/big.js\nexport function big() {}\n=== src/core.js\nexport function core() {}\n",
    );
    for i in 0..20 {
        let text = "import { big } from '../lib/vendor/big'\nimport { core } from './core'\nbig(); big(); core()\n";
        p.write(&format!("src/a{i}.js"), text);
    }
    let map = p.engine().map(None, 600).unwrap();
    assert!(
        map.find("src/core.js") < map.find("lib/vendor/big.js"),
        "{map}"
    );
    assert!(map.contains("src/core.js"), "{map}");
}

#[test]
fn uses_come_with_their_code() {
    let secret = ["hun", "ter2"].concat();
    let p = project(
        "=== src/store.py
class Store: ...
=== src/api.py
from store import (
    Other,
    Store,
)

def handler():
    made = Store(
        1,
        two=2,
    )
    return made

def signed(key):
    login(password=
        \"SECRET\", store=Store())
=== src/wide.py
from store import Store
FIRST
",
    );
    p.write(
        "src/api.py",
        p.read("src/api.py").replace("SECRET", &secret),
    );
    let wide = format!("x = [{}, Store(), {}]\n", "1".repeat(200), "2".repeat(200));
    p.write(
        "src/wide.py",
        p.read("src/wide.py").replace("FIRST\n", &wide),
    );
    let answer = find(&p, "Store", 600);
    assert!(
        answer.contains("src/api.py\n 3 import: Store,\n"),
        "{answer}"
    );
    assert!(
        answer.contains("\n 7 handler: made = Store( 1, two=2, )\n"),
        "{answer}"
    );
    assert!(
        answer.contains("\n 15 signed: \"[redacted]\", store=Store())\n"),
        "{answer}"
    );
    assert!(!answer.contains(&secret), "{answer}");
    let line = answer
        .lines()
        .find(|l| l.contains("111"))
        .expect("wide line");
    assert!(line.contains("Store()") && line.len() < 130, "{line}");
}

#[test]
fn a_list_is_called_complete_only_when_it_is() {
    let base = "=== src/shape.py
class Distance: ...
=== src/other.py
class Distance: ...
def f(): return Distance()
def g(): return Distance()
=== src/use.py
from shape import Distance
def far(): return Distance()
# Distance in a comment
def keyword(): return call(Distance=1)
def local():
    Distance = 3
    return Distance
";
    let ask = |p: &Project| find(p, "src/shape.py:Distance", 600);
    let p = project(base);
    let answer = ask(&p);
    let end = "complete list; 5 other \"Distance\" in code are different symbols: Distance src/other.py:1\n";
    assert!(answer.ends_with(end), "{answer}");
    // Text may name it for use at run time.
    p.write(
        "src/late.py",
        "\"\"\"Loads a Distance.\"\"\"\nlog(\"no Distance\")\nload(\"shape.Distance\")\n",
    );
    let answer = ask(&p);
    assert!(answer.contains("complete list; "), "{answer}");
    assert!(
        answer.contains("named in strings: src/late.py:3"),
        "{answer}"
    );
    // Code that no rule explains.
    p.write("src/odd.py", "print(Distance)\n");
    let answer = ask(&p);
    assert!(!answer.contains("complete"), "{answer}");
    assert!(
        answer.contains("not linked:\nsrc/odd.py\n 1: print(Distance)\n"),
        "{answer}"
    );
    std::fs::remove_file(p.root().join("src/odd.py")).unwrap();
    // A file that was not read.
    p.write("src/big.min.js", "var Distance=1;".repeat(2000));
    let answer = ask(&p);
    assert!(!answer.contains("complete"), "{answer}");
    assert!(answer.contains("not indexed: src/big.min.js"), "{answer}");
}

#[test]
fn unexplained_places_are_shown_instead_of_a_claim() {
    let base = "=== src/shape.py
class Distance: ...
=== src/use.py
from shape import Distance
";
    for (file, text, place) in [
        ("src/a.py", "from .gone import Distance\n", "src/a.py"),
        ("src/a.py", "from lib.shape import Distance\n", "src/a.py"),
        (
            "src/a.py",
            "import gone.shape as s\nx = s.Distance\n",
            "src/a.py",
        ),
        ("src/a.py", "def f(m): return m.Distance\n", "src/a.py"),
        // The parameter is only seen inside of the inner function.
        (
            "src/a.py",
            "def f():\n    g = lambda Distance: Distance\n    return g(Distance)\n",
            "src/a.py\n 3: return g(Distance)",
        ),
    ] {
        let p = project(base);
        p.write(file, text);
        let answer = find(&p, "src/shape.py:Distance", 600);
        assert!(!answer.contains("complete"), "{text}: {answer}");
        assert!(answer.contains(place), "{text}: {answer}");
    }
    for text in [
        "from numpy import Distance\nx = Distance()\n",
        "import numpy as np\nx = np.Distance()\n",
        "for Distance in range(3): print(Distance)\n",
        "class A:\n    def __init__(self): self.Distance = 1\n    def g(self): return self.Distance\n",
    ] {
        let p = project(base);
        p.write("src/a.py", text);
        let answer = find(&p, "src/shape.py:Distance", 600);
        assert!(answer.contains("complete list"), "{text}: {answer}");
    }
}

#[test]
fn a_cut_or_guessed_list_is_not_called_complete() {
    let p = busy();
    assert!(!find(&p, "make", 200).contains("complete"));
    assert!(!find(&p, "Store.get", 2000).contains("complete"));
}

#[test]
fn exported_names_are_not_uses() {
    let p = project(
        "=== a.py
__all__ = [\"one\"]
def one(): ...
=== b.js
function two() {}
export { two }
",
    );
    for name in ["one", "two"] {
        let json = p.engine().find_json(&[name.to_string()]).unwrap();
        assert_eq!(json["references"][0]["kind"], "import", "{json}");
    }
}

#[test]
fn several_names_share_one_limit() {
    let p = busy();
    let options = |limit| FindOptions {
        body: false,
        guesses: false,
        limit,
    };
    for names in ["Store.get, Store.load make", "Store.get Store.load,make"] {
        let answer = find(&p, names, 600);
        for start in ["Store.get  src/", "\nStore.load  src/", "\nmake  src/"] {
            assert!(answer.contains(start), "{start}: {answer}");
        }
    }
    let many = vec!["make".to_string(); 30];
    for limit in [50, 200, 600] {
        let answer = p.engine().find_all(&many, options(limit)).unwrap();
        assert!(tokens(&answer) <= limit, "over {limit}: {answer}");
        assert!(answer.contains(" not answered"), "{answer}");
    }
    let answer = find(&p, "make nothing", 600);
    assert!(answer.contains("no symbol named `nothing`"), "{answer}");
    let json = p.engine().find_json(&["make load".to_string()]).unwrap();
    assert_eq!(json[1]["symbol"]["name"], "Store.load");
    // A path may contain spaces.
    p.write("src/a b.py", "def odd(): ...\n");
    assert!(find(&p, "src/a b.py:odd", 600).starts_with("odd  src/a b.py:1\n"));
    // Several names are still several when the first one is a place.
    let answer = find(&p, "src/store.py:make src/other.py:Other.get", 600);
    assert!(answer.contains("make  src/store.py"), "{answer}");
    assert!(answer.contains("Other.get  src/other.py"), "{answer}");
}

#[test]
fn a_few_namesakes_are_each_answered() {
    let p = project(
        "=== a.py
def go(): ...
go()
=== b.py
def go(): ...
go()
",
    );
    let answer = p.engine().impact(Some("go"), None, 800).unwrap();
    for file in ["a.py:1", "b.py:1"] {
        assert!(answer.contains(file), "{answer}");
    }
    assert!(!answer.contains("symbols match"), "{answer}");
}

#[test]
fn two_prototypes_and_a_body_are_one_symbol() {
    let p = project(
        "=== a.h
int foo(int x);
=== b.c
int foo(int x);
int use1(void) { return foo(1); }
=== z.c
int foo(int x) { return x; }
",
    );
    let answer = find(&p, "foo", 600);
    assert_eq!(answer.matches("foo  z.c:1").count(), 1, "{answer}");
}

#[test]
fn a_large_file_is_mentioned_only_if_it_holds_the_name() {
    let p = project(
        "=== a.py
def real(): ...
",
    );
    p.write("big.py", "# filler\n".repeat(150_000));
    assert!(!find(&p, "real", 600).contains("big.py"));
    p.write("big.py", format!("{}real\n", "# filler\n".repeat(150_000)));
    assert!(find(&p, "real", 600).contains("big.py"));
}

#[test]
fn shorthand_exports_and_mixins_keep_their_callers() {
    let p = project(
        "=== lib.js
function a() {}
module.exports = { a }
=== use.js
const lib = require('./lib')
function u() {
  lib.a()
}
=== m.py
class Misc:
    def doubles(self, s):
        return s
class View:
    def view(self):
        return self.doubles(1)
class Widget(Misc, View):
    pass
",
    );
    let answer = find(&p, "a", 600);
    assert!(answer.contains("use.js"), "{answer}");
    let answer = find(&p, "doubles", 600);
    assert!(answer.contains("return self.doubles(1)"), "{answer}");
}

#[test]
fn symbols_of_one_name_use_the_room_they_need() {
    let mut files =
        String::from("=== src/a.py\ndef make(): return 1\n=== src/b.py\ndef make(): return 2\n");
    for i in 0..3 {
        files += &format!("=== src/use{i}.py\nfrom a import make\nx{i} = make()\n");
    }
    files += "=== src/few.py\nfrom b import make\ny = make()\nz = make()\n";
    for i in 0..22 {
        files += &format!("def caller_number_{i}(): return make() + {i}\n");
    }
    let p = project(&files);
    let answer = find(&p, "make", 1000);
    assert_eq!(answer.matches("complete list").count(), 2, "{answer}");
    let answer = p.engine().find_all(
        &["src/a.py:make".to_string(), "src/b.py:make".to_string()],
        FindOptions {
            body: false,
            guesses: false,
            limit: 1000,
        },
    );
    let answer = answer.unwrap();
    assert_eq!(answer.matches("complete list").count(), 2, "{answer}");
}

#[test]
fn tests_are_shortened_before_source() {
    let mut files = String::from("=== src/a.py\ndef make(): return 1\n");
    for i in 0..6 {
        files += &format!("=== src/use{i}.py\nfrom a import make\ndef caller(): return make()\n");
    }
    files += "=== tests/test_a.py\nfrom a import make\n";
    for i in 0..30 {
        files += &format!("def test_the_{i}th_long_name_of_a_case(): assert make()\n");
    }
    let p = project(&files);
    let answer = find(&p, "make", 500);
    assert!(
        answer.contains(" 2 caller: def caller(): return make()"),
        "{answer}"
    );
    assert!(answer.contains("tests/test_a.py: 1,2,3,4"), "{answer}");
    let answer = find(&p, "make", 700);
    assert!(
        answer.contains(" 2 caller: def caller(): return make()"),
        "{answer}"
    );
    assert!(
        answer.contains("tests/test_a.py: 1 import; 2 test_the"),
        "{answer}"
    );
    let answer = find(&p, "make", 200);
    assert!(
        answer.contains("src/use5.py: 1 import; 2 caller"),
        "{answer}"
    );
    assert!(answer.contains("tests/test_a.py: 1,2,3,4"), "{answer}");
    assert!(answer.contains("complete list"), "{answer}");
    // Nothing is left of the tests before source is cut.
    let answer = find(&p, "make", 130);
    assert!(
        answer.contains("src/use4.py") && !answer.contains("complete"),
        "{answer}"
    );
}

#[test]
fn titles_of_tests_are_short() {
    let title = "Should correctly generate static HTML files for every single route";
    let p = project(&format!(
        "=== a.ts
export function make() {{ return 1 }}
=== a.test.ts
import {{ make }} from './a'
describe('toSSG function', () => {{
  it('{title}', () => {{
    const mock = {{ go: () => make() }}
  }})
}})
"
    ));
    let answer = find(&p, "make", 1000);
    let line = answer.lines().find(|l| l.contains("const mock")).unwrap();
    assert!(
        line.starts_with(" 4 \"Should correctly generate static"),
        "{line}"
    );
    assert!(!answer.contains("HTML files for"), "{answer}");
}

/// Asks for one symbol and says whether the list was called complete.
fn is_complete(files: &str, name: &str) -> (bool, String) {
    let answer = find(&project(files), name, 1000);
    (answer.contains("complete list"), answer)
}

#[test]
fn values_out_of_containers_and_libraries_are_not_called_different() {
    let py = |rest: &str| {
        format!(
            "=== ctx.py
import json, queue, functools
from contextvars import ContextVar
from typing import Any, Optional
from lib import load, current
class Ctx:
    @property
    def ready(self): return 1
    size: int = 0
class Other:
    ready = 2
{rest}
"
        )
    };
    for rest in [
        "_var: ContextVar[\"Ctx\"] = ContextVar(\"x\")\ndef f():\n    if (c := _var.get(None)) is not None and c.ready: pass",
        "_var = ContextVar(\"x\")\ndef f():\n    c = _var.get()\n    return c.ready",
        "def f(d: dict): return d.get(1).ready",
        "def f(d: dict): return d[1].ready",
        "def f(d: list):\n    for c in d: c.ready",
        "def f(d: Any): return d.ready",
        "def f(d: object): return d.ready",
        "def f(d): return d.ready",
        "def f(d=None): return d.ready",
        "def f():\n    d = []\n    fill(d)\n    return d[0].ready",
        "def f():\n    q = queue.Queue()\n    return q.get().ready",
        "def f(): return json.loads(\"1\").ready",
        "def f(): return load().ready",
        "def f(): return current.ready",
        "def f():\n    c = functools.partial(Ctx)()\n    return c.ready",
        "def f(x):\n    c = load() or Other()\n    return c.ready",
        "def f(x):\n    c = Other() if x else load()\n    return c.ready",
        "class P:\n    def __getattr__(self, n): return getattr(Ctx(), n)\ndef f(): return P().ready",
        "def f(x): return max(x).ready",
        "def f(x): return next(iter(x)).ready",
    ] {
        let (complete, answer) = is_complete(&py(rest), "Ctx.ready");
        assert!(!complete, "{rest}\n{answer}");
    }
    let copy = "import dataclasses\ndef f(x): return dataclasses.replace(x, size=2)";
    let (complete, answer) = is_complete(&py(copy), "Ctx.size");
    assert!(!complete, "{answer}");
    for rest in [
        "def f(d: str): return d.ready",
        "def f(): return Other().ready",
        "def f(d: Optional[Other]): return d.ready",
        "def f(d: list[Other]): return d[0].ready",
        "def f(): return \" \".ready(1)",
        "def f(): return call(ready=1)",
        "def f(ready): return ready",
        "from .ready import thing",
        "import a.ready.c",
        "from . import ready",
        "import json\nx = json.ready",
    ] {
        let (complete, answer) = is_complete(&py(rest), "Ctx.ready");
        assert!(complete, "{rest}\n{answer}");
    }
}

#[test]
fn typescript_values_of_unknown_type_are_not_called_different() {
    let ts = |rest: &str| {
        format!(
            "=== ctx.ts
import {{ load }} from 'lib'
export class Ctx {{ ready() {{ return 1 }} }}
export interface Port {{ writeFile(a: string): void }}
{rest}
"
        )
    };
    for rest in [
        "function f(m: Map<string, Ctx>) { return m.get('a')!.ready() }",
        "async function f(m: Promise<any>[]) { const [a] = await Promise.all(m); return a.ready() }",
        "function f() { return JSON.parse('1').ready() }",
        "function f(x: any) { return x.ready() }",
        "function f(x: unknown) { return (x as any).ready() }",
        "function f() { return load().ready() }",
        "function f(x) { const { ready } = x; return ready() }",
        "function f(xs: any[]) { return xs.map(x => x.ready()) }",
    ] {
        let (complete, answer) = is_complete(&ts(rest), "Ctx.ready");
        let is_linked = answer.contains("used 1x");
        assert!(!complete || is_linked, "{rest}\n{answer}");
    }
    for rest in [
        "import { fn } from 'lib'\nuse({ writeFile: fn() })",
        "const c = { writeFile: () => 1 }\nuse(c)",
        "const c = { writeFile(a: string) {} }\nuse(c)",
    ] {
        let (complete, answer) = is_complete(&ts(rest), "Port.writeFile");
        assert!(!complete, "{rest}\n{answer}");
    }
    let listed = "const c: Port = { writeFile: () => 1 }";
    let (complete, answer) = is_complete(&ts(listed), "Port.writeFile");
    assert!(complete && answer.contains("implemented by"), "{answer}");
    for rest in [
        "import { ready } from 'lib'\nready()",
        "function f(ready: number) { return ready }",
        "interface Q { ready: number }",
        "import x from './ready'",
    ] {
        let (complete, answer) = is_complete(&ts(rest), "Ctx.ready");
        assert!(complete, "{rest}\n{answer}");
    }
    let tags = "=== a.tsx
export function Box() { return function Box() {} }
=== b.tsx
import { Box } from './a'
const x = <Box>
  text
</Box>
";
    let (complete, answer) = is_complete(tags, "a.tsx:Box");
    assert!(complete && answer.contains("used 2x"), "{answer}");
}

#[test]
fn go_and_java_containers_are_not_called_different() {
    for (files, name) in [
        (
            "=== go.mod
module m
=== a.go
package m
import \"container/list\"
type Ctx struct{}
func (c Ctx) Ready() int { return 1 }
func f(l *list.List) int { return l.Front().Value.(interface{ Ready() int }).Ready() }
",
            "Ctx.Ready",
        ),
        (
            "=== go.mod
module m
=== a.go
package m
import \"lib\"
type Ctx struct{}
func (c Ctx) Ready() int { return 1 }
func f(l lib.Thing) { l.Ready() }
",
            "Ctx.Ready",
        ),
        (
            "=== a/A.java
package a;
import java.util.*;
class Ctx { int ready() { return 1; } }
class B { int f(Map m) { return m.get(1).ready(); } }
",
            "Ctx.ready",
        ),
        (
            "=== a/A.java
package a;
import lib.Box;
class Ctx { int ready() { return 1; } }
class B { int f(Box<Ctx> m) { return m.take().ready(); } }
",
            "Ctx.ready",
        ),
    ] {
        let (complete, answer) = is_complete(files, name);
        assert!(!complete || answer.contains("used 1x"), "{answer}");
    }
}

#[test]
fn deep_and_crowded_files_do_not_stall_find() {
    let p = project("=== a.py\ndef make(): ...\n");
    p.write(
        "deep.py",
        format!("x = {}make{}\n", "[".repeat(50_000), "]".repeat(50_000)),
    );
    p.write("many.py", format!("x = [{}]\n", "make, ".repeat(50_000)));
    let start = std::time::Instant::now();
    let answer = find(&p, "a.py:make", 600);
    assert!(!answer.contains("complete"), "{answer}");
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

/// Every way to use `ready` that is easy to miss: when the list is called
/// complete, the line with `USE` has to be in it.
#[test]
fn uses_that_are_easy_to_miss_are_shown_or_no_claim_is_made() {
    let rust = "=== Cargo.toml
[package]
name = \"m\"
=== src/lib.rs
use std::ops::Deref;
pub struct Ctx { pub id: u32 }
impl Ctx { pub fn ready(&self) -> u32 { 1 } }
pub trait Named { fn name(&self) -> u32 { 1 } }
pub trait Greet { fn greet(&self) -> u32; }
impl<T: Named> Greet for T { fn greet(&self) -> u32 { self.name() } }
pub struct Bob;
impl Named for Bob {}
pub struct Guard(Ctx);
impl Deref for Guard { type Target = Ctx; fn deref(&self) -> &Ctx { &self.0 } }
";
    let java = "=== a/Ctx.java
package a;
public class Ctx {
  Ctx(int id) {}
  public static int ready() { return 1; }
  public static final int SIZE = 1;
}
=== a/Child.java
package a;
public class Child extends Ctx {
";
    let go = "=== go.mod
module m
=== a.go
package m
const Ready = 1
type Table map[int]string
type Ctx struct { Size int }
func (c *Ctx) Run() int { return 1 }
";
    let python = "=== ctx.py
class Ctx:
    def __init__(self): ...
    def __add__(self, other): ...
    def __enter__(self): ...
def make(): ...
=== use.py
";
    let ts = "=== ctx.ts
export class Ctx { constructor() {} ready() {} }
export function make() {}
=== use.ts
";
    let cases = [
        (
            rust,
            "fn f(g: Guard) -> u32 { g.ready() } // USE",
            "Ctx.ready",
        ),
        (
            rust,
            "fn f(g: std::sync::MutexGuard<Ctx>) -> u32 { g.ready() } // USE",
            "Ctx.ready",
        ),
        (
            rust,
            "fn f(b: Bob) -> u32 { b.greet() } // USE",
            "Greet.greet",
        ),
        (
            rust,
            "fn f(b: u32) -> u32 { b.greet() } // USE",
            "Greet.greet",
        ),
        (
            rust,
            "fn f(items: Vec<Ctx>) { for (_, c) in items.iter().enumerate() {\n c.ready(); } } // USE",
            "Ctx.ready",
        ),
        (
            rust,
            "fn f(c: impl std::borrow::Borrow<Ctx>) { c.borrow().ready(); } // USE",
            "Ctx.ready",
        ),
        (
            rust,
            "use Ctx as Other;\nfn f(c: Vec<Other>) { m!(Other); } // USE",
            "src/lib.rs:Ctx",
        ),
        (
            java,
            "  Child(int id) { super(id); } // USE\n}",
            "a/Ctx.java:3",
        ),
        (
            java,
            "}\n=== b/Use.java\npackage b;\nimport static a.Child.*;\nclass Use { int f() { return ready(); } } // USE",
            "Ctx.ready",
        ),
        (
            java,
            "}\n=== b/Use.java\npackage b;\nimport static a.Child.*;\nclass Use { int f() { return SIZE; } } // USE",
            "Ctx.SIZE",
        ),
        (
            java,
            "}\n=== b/Use.java\npackage b;\nclass Use { int f(java.util.List<a.Ctx> l) { return l.get(0).ready(); } } // USE",
            "Ctx.ready",
        ),
        (go, "var t = Table{Ready: \"a\"} // USE", "Ready"),
        (go, "var t = map[int]string{Ready: \"a\"} // USE", "Ready"),
        (
            go,
            "type Outer struct { *Ctx }\nfunc f(o Outer) { o.Run() } // USE",
            "Ctx.Run",
        ),
        (
            go,
            "type Runner interface { Run() int }\nfunc f(r Runner) { r.Run() } // USE",
            "Ctx.Run",
        ),
        (
            go,
            "type Alias = Ctx\nvar x = Alias{Size: 1} // USE",
            "Ctx.Size",
        ),
        (
            python,
            "from ctx import Ctx\ndef f(a: Ctx): return a + a # USE",
            "Ctx.__add__",
        ),
        (
            python,
            "from ctx import Ctx\nwith Ctx() as c: pass # USE",
            "Ctx.__enter__",
        ),
        (
            python,
            "from ctx import make as build\nprint(eval)(build) # USE",
            "ctx.py:make",
        ),
        (
            python,
            "from ctx import make as build\nx: Literal[build.a] = 1 # USE",
            "ctx.py:make",
        ),
        (
            python,
            "import ctx as c\nx: Literal[c.make.a] = 1 # USE",
            "ctx.py:make",
        ),
        (
            ts,
            "import { Ctx } from './ctx'\nclass B extends Ctx { constructor() { super() } } // USE",
            "Ctx.constructor",
        ),
        (
            ts,
            "import { make as build } from './ctx'\ntype T = { [P in keyof X as build<P>]: 1 } // USE",
            "ctx.ts:make",
        ),
        (
            ts,
            "import type { Ctx } from './ctx'\nfunction f(c: Partial<Ctx>) { c.ready?.() } // USE",
            "Ctx.ready",
        ),
        (
            ts,
            "import type { Ctx } from './ctx'\nfunction f(c: Ctx) { c['ready']() } // USE",
            "Ctx.ready",
        ),
    ];
    let mut wrong = Vec::new();
    for (base, rest, name) in cases {
        let files = format!("{base}{rest}\n");
        let (complete, answer) = is_complete(&files, name);
        let text = files.rsplit("=== ").next().unwrap_or_default();
        let line = text
            .lines()
            .position(|l| l.contains("USE"))
            .unwrap_or_default();
        let shown =
            answer.contains(&format!("\n {line} ")) || answer.contains(&format!("\n {line}:"));
        let text = answer.contains(&format!("named in strings: use.ts:{line}"));
        if complete && !shown && !text {
            wrong.push(format!("{rest}\n{answer}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn uses_of_another_name_are_uses_too() {
    let base = "=== measure.py
class Distance: ...
def f(): return Distance()
D = Distance
=== use.py
from measure import D
def g(): return D()
";
    let answer = find(&project(base), "Distance", 1000);
    assert!(
        answer.contains("alias D measure.py:3 used 2x in 1 file:\nuse.py\n"),
        "{answer}"
    );
    assert!(answer.contains(" 2 g: def g(): return D()\n"), "{answer}");
    assert!(
        answer.contains("complete list, alias D included"),
        "{answer}"
    );
    let answer = find(
        &project(&format!("{base}def h(x): return x.D\n")),
        "Distance",
        1000,
    );
    assert!(!answer.contains("complete list"), "{answer}");
    assert!(answer.contains("use.py\n 3: def h"), "{answer}");
    let unused = "=== a.ts
export interface Port { a: number }
type P = Port
type Q = P
=== b.ts
import { Port as Door } from './a'
let d: Door
";
    let answer = find(&project(unused), "Port", 1000);
    assert!(answer.contains("alias P a.ts:2 used 1x"), "{answer}");
    assert!(answer.contains("alias Q a.ts:3 not used"), "{answer}");
    assert!(
        answer.contains("complete list, aliases Door, P, Q included"),
        "{answer}"
    );
    // A copied value is no alias.
    let value = "=== a.py\nLIMIT = 3\nmost = LIMIT\nprint(most)\n";
    assert!(!find(&project(value), "LIMIT", 1000).contains("alias"));
}

#[test]
fn a_name_with_many_definitions_gives_a_short_choice() {
    let mut files = String::new();
    for i in 0..20 {
        let dir = if i < 3 { "tests" } else { "src" };
        files += &format!("=== {dir}/m{i}.py\nclass C{i}:\n    def all(self, x): ...\n");
        files += &format!(
            "def use{i}():\n{}",
            format!("    C{i}().all(1)\n").repeat(i % 7)
        );
    }
    let answer = find(&project(&files), "all", 1000);
    assert!(
        answer.starts_with("20 symbols match:\nC13.all src/m13.py:2, 6 uses: def all(self, x)\n"),
        "{answer}"
    );
    assert!(
        answer.ends_with("+5 more; name one by its place, as in: find src/m13.py:2\n"),
        "{answer}"
    );
    assert!(!answer.contains("tests/"), "{answer}");
}

#[test]
fn completeness_is_only_claimed_where_it_was_checked() {
    let rust = "=== src/lib.rs\nfn make() {}\nfn f() { make() }\n";
    let (complete, answer) = is_complete(rust, "make");
    assert!(
        !complete && !answer.contains("different symbol"),
        "{answer}"
    );
    assert!(is_complete("=== a.js\nfunction make() {}\nmake()\n", "make").0);
}

#[test]
fn find_and_impact_accept_absolute_and_windows_style_paths() {
    let p = project("=== src/a b.py\ndef run():\n    return 1\ndef caller(): return run()\n");
    let mut engine = p.engine();
    let path = engine.root().join("src/a b.py");
    let absolute = path.to_str().unwrap();
    for name in [format!("{absolute}:2:5"), r".\src\a b.py:run".to_string()] {
        let answer = find(&p, &name, 500);
        assert!(answer.contains("caller"), "{answer}");
        let impact = engine.impact(Some(&name), None, 500).unwrap();
        assert!(impact.contains("caller"), "{impact}");
    }
    assert_eq!(engine.references(absolute, 1).unwrap().len(), 1);
}

#[test]
fn failed_qualified_lookup_does_not_attribute_unrelated_calls() {
    let p = project("=== src.py\ndef caller(item): item.upload()\n");
    let failure = |name| {
        p.engine()
            .impact(Some(name), None, 500)
            .unwrap_err()
            .to_string()
    };
    assert!(failure("upload").contains("used but not defined here"));
    assert!(!failure("Missing.upload").contains("used but not defined here"));
}

#[test]
fn skipped_changes_are_not_removed_symbols() {
    let p = project("=== lib.js\nfunction keep() { return 1; }\n");
    p.git(&["init", "-q"]);
    p.commit();
    p.write("lib.js", "function keep(){return 2;}".repeat(2000));
    let answer = impact(&p);
    assert!(
        answer.contains("lib.js (not indexed: minified)"),
        "{answer}"
    );
    assert!(!answer.contains("removed"), "{answer}");
    for query in ["lib.js:1", "lib.js:keep"] {
        let error = p
            .engine()
            .impact(Some(query), None, 500)
            .unwrap_err()
            .to_string();
        assert!(error.contains("not indexed (minified)"), "{error}");
    }
}

#[test]
fn mixed_find_errors_respect_unicode_budget() {
    let p = project("=== a.py\ndef ok(): pass\n");
    let query = format!("ok {}", "雪".repeat(250));
    let answer = find(&p, &query, 150);
    assert!(answer.contains("no symbol named"), "{answer}");
    assert!(tokens(&answer) <= 150, "{answer}");
}

#[cfg(unix)]
#[test]
fn literal_backslash_file_wins_over_normalized_path() {
    let p = project("=== src/a.py\ndef nested(): pass\n");
    p.write(r"src\a.py", "def literal(): pass\n");
    assert!(find(&p, r"src\a.py:1", 300).starts_with("literal "));
}

#[test]
fn unicode_routes_fit_the_shared_token_estimate() {
    let p = project("=== app.py\nfrom flask import Flask\napp = Flask(__name__)\n");
    let mut code = p.read("app.py");
    for i in 0..20 {
        code.push_str(&format!(
            "@app.get('/雪雪雪雪雪雪/{i}')\ndef handler{i}(): pass\n"
        ));
    }
    p.write("app.py", code);
    let answer = p.engine().surface(70).unwrap();
    assert!(
        answer.contains("雪") && answer.contains("omitted"),
        "{answer}"
    );
    assert!(tokens(&answer) <= 70, "{answer}");
}

#[test]
fn impact_answers_several_names_and_a_few_namesakes() {
    let p = project(
        "=== a.py
def one(): ...
def two(): ...
one()
two()
",
    );
    for name in ["b", "c", "d"] {
        p.write(&format!("{name}.py"), "def go(): ...\ngo()\n");
    }
    let impact = |name: &str, limit| p.engine().impact(Some(name), None, limit).unwrap();
    let answer = impact("one a.py:two, missing", 800);
    for part in ["one a.py:1\n", "two a.py:2\n", "no symbol named `missing`"] {
        assert!(answer.contains(part), "{answer}");
    }
    let answer = impact("go", 800);
    assert_eq!(answer.matches("used 1x:").count(), 3, "{answer}");
    // Without room for all of them in full there is a choice instead.
    for i in 0..60 {
        let text = "from d import go\ndef caller(): go()\n";
        p.write(&format!("users/of_the_last_{i}.py"), text);
    }
    let answer = impact("go", 300);
    assert!(answer.starts_with("3 symbols match"), "{answer}");
    assert!(tokens(&impact("one two", 100)) <= 100);
}

#[test]
fn impact_says_where_uncertain_uses_are() {
    let p = project(
        "=== a.py
class A:
    def run(self): ...
class B:
    def run(self): ...
def maybe(x): x.run()
=== b.py
def perhaps(x):
    x.run()
    x.run()
    x.run()
    x.run()
",
    );
    let answer = p.engine().impact(Some("A.run"), None, 800).unwrap();
    assert!(
        answer.contains("+5 uses uncertain: a.py:5 b.py:2,3,4,…\n"),
        "{answer}"
    );
    assert!(!answer.contains("complete list"), "{answer}");
    for i in 0..40 {
        p.write(&format!("more/m{i}.py"), "def f(x): x.run()\n");
    }
    let answer = p.engine().impact(Some("A.run"), None, 800).unwrap();
    assert!(answer.contains("+27 files with uncertain uses"), "{answer}");
}

#[test]
fn impact_claims_a_complete_list_only_where_find_does() {
    let p = project(
        "=== a.py
class Shape: ...
def area(): ...
def other(): ...
def scale(): ...
def width(): ...
Alias = Shape
area()
=== b.py
from a import other, scale
print(getattr(x, 'width'))
other()
=== test_b.py
from a import scale
def test_scale(): scale()
=== c.rs
fn solo() {}
fn main() { solo() }
",
    );
    let both = |name: &str| {
        let impact = p.engine().impact(Some(name), None, 800).unwrap();
        let is_claimed = |text: &str| text.contains("complete list");
        assert!(!is_claimed(&impact) || is_claimed(&find(&p, name, 800)));
        impact
    };
    assert!(both("area").contains("used 1x:\na.py: 7\ncomplete list\n"));
    assert!(both("other").contains("complete list\n"));
    assert!(both("scale").contains("complete list outside tests\n"));
    // Another name for it, whose uses impact does not follow.
    assert!(!both("Shape").contains("complete list"));
    // Not claimed for this language.
    assert!(!both("solo").contains("complete list"));
    // Too little room to show every use.
    let many = "from a import area\ndef caller(): area()\n";
    for i in 0..60 {
        p.write(&format!("users/of_the_area_{i}.py"), many);
    }
    let answer = p.engine().impact(Some("area"), None, 200).unwrap();
    assert!(!answer.contains("complete list"), "{answer}");
}

#[test]
fn a_function_kept_as_a_default_is_not_all_accounted_for() {
    let p = project(
        "=== a.py
def escape(text): ...
def dump(value, *, escape=escape):
    return escape(value)
def load(
    value,
    using: object = (escape, 1),
): return using[0](value)
class Page:
    def show(self, by=escape): by(1)
short = lambda v, e=escape: e(v)
def plain(): ...
def once(value=plain()): ...
",
    );
    let answer = find(&p, "escape", 800);
    let claim = "complete list, except calls through parameter `escape` of dump a.py:2, `using` of load a.py:4, `by` of Page.show a.py:9 +1";
    assert!(answer.contains(claim), "{answer}");
    let impact = p.engine().impact(Some("escape"), None, 800).unwrap();
    assert!(impact.contains(claim), "{impact}");
    // The use is one of the function that has the parameter.
    assert!(answer.contains(" 2 dump: def dump("), "{answer}");
    assert!(find(&p, "dump", 800).contains("calls escape:1"));
    // The result is kept here, not the function.
    let answer = find(&p, "plain", 800);
    assert!(answer.contains("\ncomplete list\n"), "{answer}");
}

#[test]
fn names_from_elsewhere_say_how_many_files_use_them() {
    let p = project("=== a.py\nfar()\n=== b.py\nfar()\n=== c.py\nfar()\n");
    let error = || {
        let error = p.engine().impact(Some("far"), None, 500).unwrap_err();
        error.to_string()
    };
    assert!(error().contains("here: a.py:1, b.py:1, c.py:1;"));
    p.write("d.py", "far()\n");
    p.write("e.py", "far()\n");
    p.write("f.py", "'far'\n");
    let error = error();
    assert!(error.contains("c.py:1, +2 more files;"), "{error}");
}

#[test]
fn impact_covers_submodules_and_says_what_it_did_not_compare() {
    let inner = project("=== lib.py\ndef keep():\n    return 1\n");
    inner.git(&["init", "-q"]);
    inner.commit();
    let p = project("=== a.py\ndef one(): ...\n");
    p.git(&["init", "-q"]);
    p.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        inner.root().to_str().unwrap(),
        "sub",
    ]);
    p.commit();
    assert_eq!(impact(&p), "uncommitted changes: none\n");
    p.write("sub/lib.py", "def keep():\n    return 2\n");
    let answer = impact(&p);
    assert!(answer.contains("1 file, 1 symbol"), "{answer}");
    assert!(answer.contains("body changed: keep sub/lib.py:1"));
    std::fs::remove_dir_all(p.root().join("sub")).unwrap();
    assert_eq!(
        impact(&p),
        "uncommitted changes: none\nnot compared: sub (submodule)\n"
    );
}
