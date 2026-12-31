mod common;
use common::project;
use mapout::{
    graph::DefId,
    lang::{extract, language_of},
};

#[test]
fn nested_patterns_and_calls() -> anyhow::Result<()> {
    for (path, pre, left, right, post) in [
        ("x.py", "def f():\n ", "[", "]", " = x"),
        ("x.js", "const ", "[", "]", " = x;"),
        ("x.ts", "let ", "[", "]", " = x;"),
        ("x.tsx", "let ", "[", "]", " = x;"),
        ("x.rs", "use ", "a::{", "}", ";"),
        (
            "x.java",
            "class X { boolean f(Object o){return o instanceof ",
            "A(",
            ")",
            ";}}",
        ),
        ("x.go", "package x\nvar y = []X", "{", "}", ""),
        ("x.c", "void f(){", "f(", ")", ";}"),
        ("x.cpp", "void f(){", "f(", ")", ";}"),
    ] {
        let src = format!("{pre}{}x{}{post}", left.repeat(5000), right.repeat(5000));
        let lang = language_of(path).ok_or_else(|| anyhow::anyhow!("unknown fixture"))?;
        let facts = extract(path, lang, src.as_bytes());
        assert_eq!(facts.skipped, Some(mapout::facts::Skip::Complex), "{path}");
    }
    Ok(())
}

#[test]
fn inheritance_chain() -> anyhow::Result<()> {
    let p = project("");
    let mut src = String::new();
    for i in 0..5000 {
        src.push_str(&format!("class C{i}(C{}): pass\n", i + 1));
    }
    p.write("a.py", src);
    let mut e = p.engine();
    e.refresh()?;
    e.graph().prepare_heirs();
    assert!(!e.graph().heirs(DefId { file: 0, def: 1 }).is_empty());
    Ok(())
}

#[test]
fn sibling_roots() -> anyhow::Result<()> {
    let p = project(
        "=== Cargo.toml\n[package]\nname='a'\n=== tests/a/b/lib.rs\nuse crate::x;\n=== tests/a/b/main.rs\nfn main(){}",
    );
    let mut e = p.engine();
    e.refresh()?;
    for f in [1, 2] {
        assert_eq!(e.graph().crate_root(f), f);
        assert_eq!(e.graph().rust_parent(f), None);
    }
    Ok(())
}

#[test]
fn star_ring() -> anyhow::Result<()> {
    let p = project("=== target.py\ndef absent(): pass\n");
    for (a, b) in [("a", "b"), ("b", "a")] {
        p.write(
            &format!("{a}.py"),
            format!("{}absent()\n", format!("from {b} import *\n").repeat(1500)),
        );
    }
    p.engine().references("target.py", 1)?;
    Ok(())
}

#[test]
fn common_name() -> anyhow::Result<()> {
    let p = project("");
    p.write(
        "a.py",
        "def f(): pass\n".repeat(50_000) + &"f()\n".repeat(1000),
    );
    let mut e = p.engine();
    e.map(None, 200)?;
    assert_eq!(e.references("a.py", 1)?.len(), 1000);
    Ok(())
}

#[test]
fn repeated_construct() -> anyhow::Result<()> {
    let p = project("");
    p.write("x.py", "f()\n".repeat(250_000));
    p.engine().refresh()?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn installer_rejects_links_and_directories_before_download() -> anyhow::Result<()> {
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
        process::Command,
    };
    for target in [".mapout/.gitignore", ".mapout/bin/mapout", ""] {
        for link in [true, false] {
            let p = project("=== curl\n#!/bin/sh\nprintf '%s ' \"$@\" > called\nexit 1\n");
            fs::set_permissions(p.root().join("curl"), fs::Permissions::from_mode(0o755))?;
            fs::create_dir_all(p.root().join(".mapout/bin"))?;
            if !target.is_empty() {
                if link {
                    symlink("missing", p.root().join(target))?;
                } else {
                    fs::create_dir(p.root().join(target))?;
                }
            }
            let mut command = Command::new("sh");
            if target.is_empty() && !link {
                command.env("MAPOUT_BASE_URL", "http://mirror");
            } else {
                command.env_remove("MAPOUT_BASE_URL");
            }
            let output = command
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/install.sh"))
                .arg("--local")
                .current_dir(p.root())
                .env("PATH", format!("{}:/usr/bin:/bin", p.root().display()))
                .output()?;
            assert!(!output.status.success());
            if target.is_empty() {
                let args = fs::read_to_string(p.root().join("called"))?;
                if link {
                    assert!(
                        args.contains("--proto =https") && args.contains("--proto-redir =https")
                    );
                } else {
                    assert!(args.contains("http://mirror/") && !args.contains("--proto"));
                }
            } else {
                assert!(!p.root().join("called").exists());
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn ignore_files_cannot_redirect_the_walk() -> anyhow::Result<()> {
    let outside = project("=== rules\n*.py\n");
    let p = project("=== real.py\nx=1\n=== sub/.gitignore\nhidden.py\n=== sub/hidden.py\ny=1\n");
    std::os::unix::fs::symlink(outside.root().join("rules"), p.root().join(".gitignore"))?;
    let mut e = p.engine();
    e.refresh()?;
    assert!(e.graph().file_at("real.py").is_some());
    assert!(e.graph().file_at("sub/hidden.py").is_none());
    Ok(())
}

#[test]
fn cyclic_tsconfig() -> anyhow::Result<()> {
    let p = project(
        "=== a.ts\nimport {foo} from 'missing'; foo();\n=== b.ts\nexport function foo() {}\n",
    );
    p.write(
        "tsconfig.json",
        format!(
            r#"{{"extends":[{}]}}"#,
            vec![r#""./tsconfig""#; 30].join(",")
        ),
    );
    p.engine().references("b.ts", 1)?;
    Ok(())
}

#[test]
fn many_fields() -> anyhow::Result<()> {
    let p = project("");
    let mut source = String::from("class A:\n def f(self):\n");
    for i in 0..30000 {
        source.push_str(&format!("  self.x{i}=1\n"));
    }
    p.write("a.py", source);
    let mut e = p.engine();
    e.refresh()?;
    assert_eq!(e.graph().file(0).defs.len(), 30002);
    Ok(())
}

#[test]
fn long_type_and_parent_chains() -> anyhow::Result<()> {
    use mapout::facts::{Lang, Ty};
    let mut f = extract("a.py", Lang::Python, b"class C: pass");
    f.tys.push(Ty::Def(0));
    for i in 0..5000 {
        f.tys.push(Ty::Seq(f.tys.len() as u32 - 1));
        let mut d = f.defs[0].clone();
        d.parent = Some(i);
        f.defs.push(d);
    }
    assert_eq!(f.type_text(f.tys.len() as u32 - 1), "C");
    assert_eq!(f.qualified(5000).len(), 10001);
    Ok(())
}

/// Deep but plausible code is read, all the way down to the limit.
#[test]
fn deep_code_is_still_read() -> anyhow::Result<()> {
    let p = project("");
    let calls = |n: usize| format!("{}1{}", "target(".repeat(n), ")".repeat(n));
    let lists = |n: usize| format!("{}1{}", "[".repeat(n), "]".repeat(n));
    for n in [150, 230, 320, 480, 900] {
        let (c, l) = (calls(n), lists(n));
        p.write(
            &format!("d{n}/a.py"),
            format!("def target(x): pass\nx = {c}\n{l} = y\nz = {l}\n"),
        );
        p.write(
            &format!("d{n}/a.ts"),
            format!("function target(x) {{}}\nconst x = {c}\nconst {l} = y\n"),
        );
        p.write(
            &format!("d{n}/a.rs"),
            format!("fn target(x: u8) {{}}\nfn f() {{ {c}; let {l} = y; }}\n"),
        );
        p.write(
            &format!("d{n}/a.go"),
            format!("package a\nfunc target(x int) int {{ return 1 }}\nvar x = {c}\n"),
        );
        p.write(
            &format!("d{n}/A.java"),
            format!("class A {{ int target(int x) {{ return 1; }}\nint x = {c}; }}\n"),
        );
        p.write(
            &format!("d{n}/a.cpp"),
            format!("int target(int x);\nint x = {c};\n"),
        );
        p.write(
            &format!("d{n}/chain.py"),
            format!("def target(x): pass\ny = q{}\n", ".a(target(1))".repeat(n)),
        );
        p.write(
            &format!("d{n}/sum.js"),
            format!(
                "function target() {{}}\nconst s = 1{}\n",
                " + target()".repeat(n)
            ),
        );
    }
    let mut engine = p.engine();
    engine.refresh()?;
    let skipped: Vec<_> = engine
        .files()
        .iter()
        .filter(|f| f.skipped.is_some())
        .map(|f| f.path.clone())
        .collect();
    println!("skipped {skipped:?}");
    assert!(
        skipped
            .iter()
            .all(|f| f.starts_with("d480") || f.starts_with("d900")),
        "{skipped:?}"
    );
    Ok(())
}

#[test]
fn large_normal_file_is_indexed() -> anyhow::Result<()> {
    let p = project("");
    let mut big = String::with_capacity(950_000);
    for i in 0..12_800 {
        big.push_str(&format!(
            "def f{i}(): return [1,2,3,4,5,6,7,8,9,0,1,2,3,4,5,6,7,8,9,0,1,2,3,4,5]\n"
        ));
    }
    assert!(big.len() > 850_000 && big.len() < 1_000_000);
    p.write("big.py", big);

    let mut nested = String::from("const root = {\n");
    for i in 0..30 {
        nested.push_str(&format!("k{i}: {{\n"));
    }
    nested.push_str(&" // padding comment\n".repeat(18_000));
    nested.push_str("leaf: 1,\n");
    for _ in 0..30 {
        nested.push_str("},\n");
    }
    nested.push_str("};\n");
    assert!(nested.len() > 300_000 && nested.len() < 1_000_000);
    p.write("nested.js", nested);

    let mut e = p.engine();
    e.refresh()?;
    for name in ["big.py", "nested.js"] {
        let id = e
            .graph()
            .file_at(name)
            .ok_or_else(|| anyhow::anyhow!("missing {name}"))?;
        assert_eq!(e.graph().file(id).skipped, None, "{name}");
    }
    Ok(())
}

#[test]
fn ignore_precedence_and_gitdir_exclude() -> anyhow::Result<()> {
    let gitdir = tempfile::tempdir()?;
    std::fs::create_dir_all(gitdir.path().join("info"))?;
    std::fs::write(gitdir.path().join("info/exclude"), "excluded.js\n")?;

    let p = project(
        "=== .ignore\n*.py\n=== .gitignore\nBuild/\n=== sub/.gitignore\n!keep.py\n!excluded.js\n=== drop.py\nx=1\n=== sub/keep.py\nx=1\n=== excluded.js\nlet x = 1;\n=== sub/excluded.js\nlet x = 1;\n=== build/a.js\nlet x = 1;\n",
    );
    p.write(".git", format!("gitdir: {}\n", gitdir.path().display()));

    let mut e = p.engine();
    e.refresh()?;
    assert!(e.graph().file_at("drop.py").is_none());
    assert!(e.graph().file_at("excluded.js").is_none());
    assert!(e.graph().file_at("sub/keep.py").is_some());
    assert!(e.graph().file_at("sub/excluded.js").is_some());
    assert_eq!(
        e.graph().file_at("build/a.js").is_none(),
        cfg!(any(target_os = "macos", target_os = "windows"))
    );

    // Worktree gitdir pointing to a commondir.
    let worktree = tempfile::tempdir()?;
    let common = worktree.path().join("common");
    let wt = worktree.path().join("wt");
    std::fs::create_dir_all(common.join("info"))?;
    std::fs::create_dir_all(&wt)?;
    std::fs::write(common.join("info/exclude"), "from_common.py\n")?;
    std::fs::write(wt.join("commondir"), "../common\n")?;
    let p2 = project("=== from_common.py\nx=1\n=== keep.py\nx=1\n");
    p2.write(".git", format!("gitdir: {}\n", wt.display()));
    let mut e2 = p2.engine();
    e2.refresh()?;
    assert!(e2.graph().file_at("from_common.py").is_none());
    assert!(e2.graph().file_at("keep.py").is_some());

    #[cfg(unix)]
    {
        let outside = project("=== rules\nkeep.py\n");
        let p3 = project("=== keep.py\nx=1\n");
        let gd = tempfile::tempdir()?;
        std::fs::create_dir_all(gd.path().join("info"))?;
        std::os::unix::fs::symlink(outside.root().join("rules"), gd.path().join("info/exclude"))?;
        p3.write(".git", format!("gitdir: {}\n", gd.path().display()));
        let mut e3 = p3.engine();
        e3.refresh()?;
        assert!(e3.graph().file_at("keep.py").is_some());
    }
    Ok(())
}

/// Rules that are slow to compile, different for each `n`.
fn costly_rules(n: usize, lines: usize) -> String {
    (0..lines)
        .map(|i| format!("a{n}b{i}{}\n", "*?[a-z]".repeat(500)))
        .collect()
}

#[test]
fn too_many_ignore_rules_close_folders_instead_of_opening_them() -> anyhow::Result<()> {
    let p = project("=== .gitignore\nroot_private.py\n=== root_private.py\nx=1\n");
    p.write("ok/.gitignore", "private.py\n");
    p.write("ok/private.py", "x=1");
    p.write("ok/app.py", "def shared(): pass\n");
    for n in 0..7 {
        p.write(
            &format!("big{n:02}/.gitignore"),
            format!("private.py\n{}", costly_rules(n, 200)),
        );
        for name in ["private.py", "sub/app.py", "app.py"] {
            p.write(&format!("big{n:02}/{name}"), "def hidden(): pass\n");
        }
    }
    let mut seen = Vec::new();
    for _ in 0..2 {
        let mut e = p.engine();
        e.refresh()?;
        let files: Vec<String> = e.files().iter().map(|f| f.path.clone()).collect();
        assert_eq!(files, ["ok/app.py"]);
        let map = e.map(None, 2000)?;
        assert!(map.contains("not indexed: big00/, big01/"), "{map}");
        let found = e.find(
            "shared",
            mapout::FindOptions {
                body: false,
                guesses: false,
                limit: 2000,
            },
        )?;
        assert!(found.contains("not indexed: big00/"), "{found}");
        assert!(!found.contains("complete list"), "{found}");
        seen.push(map);
    }
    assert!(seen.iter().all(|map| *map == seen[0]));
    Ok(())
}

#[test]
fn unusable_ignore_rules_close_only_their_folder() -> anyhow::Result<()> {
    let p = project("=== a.py\nx=1\n=== sub/b.py\nx=1\n");
    // Over the size that is read.
    p.write("sub/.gitignore", "c.py\n".repeat(250_000));
    // Long, but fine. Later lines win over earlier ones.
    let names: String = (0..40_000).map(|i| format!("/y{i}\n")).collect();
    let long = "x".repeat(5000);
    p.write(
        "long/.gitignore",
        format!("e.py\n{names}{long}\nd.py\n!e.py\n"),
    );
    p.write("long/d.py", "x=1");
    p.write("long/e.py", "x=1");
    let mut e = p.engine();
    e.refresh()?;
    let files: Vec<&str> = e.files().iter().map(|f| f.path.as_str()).collect();
    assert_eq!(files, ["a.py", "long/e.py"]);
    assert!(e.map(None, 500)?.contains("not indexed: sub/"));
    Ok(())
}

#[test]
fn rereading_the_same_comments_is_bounded() {
    let line = "    # hello world hello world hello world hello world\n";
    let source = |size: usize| format!("def g():\n{}    pass\n", line.repeat(size / line.len()));
    for (size, skipped) in [
        (100_000, None),
        (900_000, Some(mapout::facts::Skip::Complex)),
    ] {
        let facts = extract("a.py", mapout::facts::Lang::Python, source(size).as_bytes());
        assert_eq!(facts.skipped, skipped, "{size}");
    }
}
