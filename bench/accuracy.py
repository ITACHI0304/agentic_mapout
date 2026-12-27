#!/usr/bin/env python3
"""Reference accuracy, judged by a language server that neither tool uses.

  accuracy.py truth REPO --lang py|ts|c [--tools NODE_MODULES] --out truth.json [--n 60 --seed 1]
  accuracy.py score REPO --truth truth.json --mapout BIN [--codegraph BIN --cg-repo COPY] [--misses]

A reference is a (file, line) that uses the symbol. Imports, export lists, comments and
the definition are left out for every tool. The judge only sees uses it can prove, so real uses on untyped
values count against whichever tool reports them.
"""
import argparse, json, os, random, re, shutil, subprocess, tempfile, threading, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import quote, unquote

KINDS = {5: "class", 6: "method", 12: "function", 23: "class"}
# Imports and export lists, by file type.
UNSCORED = {
    ".py": r"^[ \t]*(?:from\s+[\w.]+\s+import\s*(?:\([^)]*\)|(?:.*\\\n)*.*)|import\s+[\w.].*)"
           r"|^__all__\s*(?::[^=]+)?\+?=\s*[\[(][^\])]*[\])]",
    ".ts": r"^(?:import|export)\s+(?:type\s+)?(?:[\w*{][^;'\"()=]*?\sfrom\s*)?['\"][^'\"]+['\"]|^export\s+(?:type\s+)?\{[^}]*\}",
    ".c": r"^[ \t]*#[ \t]*include.*|^[ \t]*using\s+[\w:]+;",
}
EXTENSIONS = {"py": (".py",), "ts": (".ts", ".tsx"), "c": (".c", ".cc", ".cpp", ".h", ".hpp")}
# The judge works on a copy whose config covers every file, so tests and examples resolve too.
JUDGE_CONFIG = {
    "py": ("pyrightconfig.json", {"include": ["."], "extraPaths": ["src", "."], "typeCheckingMode": "off"}),
    "ts": ("tsconfig.json", {"include": ["**/*"], "exclude": ["node_modules"], "compilerOptions": {
        "target": "esnext", "module": "esnext", "moduleResolution": "bundler", "jsx": "react-jsx", "strict": True,
        "allowImportingTsExtensions": True, "noEmit": True, "skipLibCheck": True}}),
}
SKIP = {"node_modules", ".git", ".codegraph", ".mapout", "dist", "build"}


class Lsp:
    def __init__(self, cmd, root):
        self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.id, self.replies, self.cv = 0, {}, threading.Condition()
        threading.Thread(target=self._read, daemon=True).start()
        uri = to_uri(root)
        self.call("initialize", {
            "processId": os.getpid(), "rootUri": uri, 
            "workspaceFolders": [{"uri": uri, "name": "r"}],
            "capabilities": {"textDocument": {"documentSymbol": {"hierarchicalDocumentSymbolSupport": True}},
                             "workspace": {"configuration": True, "workspaceFolders": True}}})
        self.send({"method": "initialized", "params": {}})

    def send(self, msg):
        data = json.dumps({"jsonrpc": "2.0", **msg}).encode()
        self.p.stdin.write(b"Content-Length: %d\r\n\r\n" % len(data) + data)
        self.p.stdin.flush()

    def _read(self):
        out = self.p.stdout
        while True:
            size = 0
            while (line := out.readline()) not in (b"\r\n", b""):
                if line.lower().startswith(b"content-length"):
                    size = int(line.split(b":")[1])
            if not size:
                return
            msg = json.loads(out.read(size))
            if "method" in msg and "id" in msg:
                items = (msg.get("params") or {}).get("items", [])
                self.send({"id": msg["id"], "result": [{} for _ in items] if "configuration" in msg["method"] else None})
            elif "id" in msg:
                with self.cv:
                    self.replies[msg["id"]] = msg
                    self.cv.notify_all()

    def call(self, method, params, timeout=600):
        self.id += 1
        me = self.id
        self.send({"id": me, "method": method, "params": params})
        with self.cv:
            if not self.cv.wait_for(lambda: me in self.replies, timeout):
                raise TimeoutError(method)
            msg = self.replies.pop(me)
        if "error" in msg:
            raise RuntimeError(f"{method}: {msg['error']}")
        return msg["result"]

    def open(self, path, lang):
        self.send({"method": "textDocument/didOpen", "params": {"textDocument": {
            "uri": to_uri(path), "languageId": lang, "version": 1, "text": path.read_text(errors="replace")}}})


def to_uri(p):
    return "file://" + quote(str(p))


def files(root, lang):
    return sorted(p for p in root.rglob("*") if p.suffix in EXTENSIONS[lang] and not p.name.endswith(".d.ts")
                  and not SKIP & set(p.relative_to(root).parts))


def unscored_lines(path):
    """Lines no tool is scored on: imports, export lists, and comment lines (type names in JSDoc are not uses)."""
    text = path.read_text(errors="replace")
    comment = r"\s*#" if path.suffix == ".py" else r"\s*(//|/\*|\*)"
    found = {n for n, line in enumerate(text.split("\n"), 1) if re.match(comment, line)}
    for m in re.finditer(next(UNSCORED[e[0]] for e in EXTENSIONS.values() if path.suffix in e), text, re.M):
        first = text.count("\n", 0, m.start()) + 1
        found |= set(range(first, first + m.group().count("\n") + 1))
    return found


def truth(a):
    work = tempfile.TemporaryDirectory()
    root = Path(work.name).resolve() / "repo"
    shutil.copytree(a.repo, root, symlinks=True, ignore=shutil.ignore_patterns(*SKIP))
    if a.lang == "c":
        units = [f for f in files(root, "c") if f.suffix not in (".h", ".hpp") and "third_party" not in f.parts]
        include = [root, *(d for d in root.rglob("include") if d.is_dir())]
        flags = [f"-I{d}" for d in include] + a.flags.split()
        config = [{"directory": str(root), "file": str(f), "arguments": ["clang", *flags, "-c", str(f)]} for f in units]
        name, server = "compile_commands.json", ["clangd", "--background-index", "-j=4", "--limit-references=0"]
    else:
        name, config = JUDGE_CONFIG[a.lang]
        bins = Path(a.tools).resolve() / ".bin"
        server = [str(bins / "pyright-langserver"), "--stdio"] if a.lang == "py" else [str(bins / "tsc"), "--lsp", "--stdio"]
    (root / name).write_text(json.dumps(config))
    lsp = Lsp(server, root)
    lsp.send({"method": "workspace/didChangeConfiguration", "params": {"settings": {}}})
    if a.lang == "c":  # clangd reads the project only after a first file is opened
        lsp.open(units[0], "cpp")
    done = -1
    while done != (done := len(list(root.glob(".cache/clangd/index/*")))) or done == 0 and a.lang == "c":
        time.sleep(a.settle)
    lang = {"py": "python", "ts": "typescript", "c": "cpp"}[a.lang]
    every = files(root, a.lang)
    rng = random.Random(a.seed)
    pool = [f for f in every if not re.search(r"(^|/)(tests?|__tests__|docs|examples|runtime-tests|benchmarks|locale|migrations|third_party)/|\.test\.|_test\.|(^|/)test\.", str(f.relative_to(root)))]
    rng.shuffle(pool)
    picked, imports, start = [], {}, time.time()

    def symbols(items, inside_function=False):
        for s in items or []:
            if s["kind"] in KINDS and not inside_function and re.match(r"^[A-Za-z_]\w*$", s["name"]):
                yield s
            yield from symbols(s.get("children"), inside_function or s["kind"] in (6, 12))

    for f in pool:
        if len(picked) >= a.n:
            break
        lsp.open(f, lang)
        doc = {"uri": to_uri(f)}
        options = [s for s in symbols(lsp.call("textDocument/documentSymbol", {"textDocument": doc}))
                   if not s["name"].startswith("__")]
        for s in rng.sample(options, min(a.per_file, len(options))):
            pos = s["selectionRange"]["start"]
            refs = lsp.call("textDocument/references", {"textDocument": doc, "position": pos,
                                                        "context": {"includeDeclaration": False}}) or []
            uses = set()
            for r in refs:
                p = Path(unquote(r["uri"][7:]))
                line = r["range"]["start"]["line"] + 1
                if p not in imports:
                    imports[p] = unscored_lines(p)
                if root in p.parents and line not in imports[p] and (p, line) != (f, pos["line"] + 1):
                    uses.add((str(p.relative_to(root)), line))
            if uses:
                picked.append({"name": s["name"], "kind": KINDS[s["kind"]], "path": str(f.relative_to(root)),
                               "line": pos["line"] + 1, "start": s["range"]["start"]["line"] + 1, "uses": sorted(uses)})
    lsp.p.kill()
    Path(a.out).write_text(json.dumps(picked, indent=1))
    print(f"{len(picked)} symbols, {sum(len(p['uses']) for p in picked)} uses, {time.time() - start:.0f}s")


def run_json(cmd, cwd):
    r = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, timeout=120)
    try:
        return json.loads(r.stdout)
    except json.JSONDecodeError:
        return None


def ask_mapout(a, s):
    d = run_json([str(Path(a.mapout).resolve()), "find", f"{s['path']}:{s['line']}", "--json"], a.repo)
    return None if d is None else [(r["path"], r["line"], r["confidence"]) for r in d.get("references", []) if r["kind"] != "import"]


def ask_codegraph(a, s):
    d = run_json([str(Path(a.codegraph).resolve()), "callers", s["name"], "-f", s["path"], "-l", "100000", "-j"], a.cg_repo)
    if d is None:
        return None
    near = [x for x in d.get("definitions", []) if x["definition"]["filePath"] == s["path"]
            and abs(x["definition"]["startLine"] - s["line"]) <= 6]
    if not near:
        return None
    best = min(near, key=lambda x: abs(x["definition"]["startLine"] - s["line"]))
    return [(c["filePath"], n, "exact") for c in best["callers"] for n in c["lines"]]


def score(a):
    root, picked = Path(a.repo).resolve(), json.loads(Path(a.truth).read_text())
    cache = {}

    def unscored(p, line):
        if p not in cache:
            cache[p] = unscored_lines(root / p) if (root / p).is_file() else set()
        return line in cache[p]

    # Score only file types the judge's sample and both tools cover.
    judge = next(set(e) for e in EXTENSIONS.values() if Path(picked[0]["path"]).suffix in e)
    tools = [("mapout", ask_mapout)] if a.mapout else []
    if a.codegraph:
        tools.append(("codegraph", ask_codegraph))
    print(f"{'tool':<18}{'precision':>10}{'recall':>8}{'F1':>7}{'per-symbol F1':>15}{'perfect':>9}{'no answer':>11}")
    for name, ask in tools:
        with ThreadPoolExecutor(4) as pool:
            answers = list(pool.map(lambda s: ask(a, s), picked))
        for label, keep in ([("all links", {"exact", "guess"}), ("exact only", {"exact"})] if name == "mapout" else [("", {"exact"})]):
            hit = said = real = perfect = none = 0
            each = []
            for s, got in zip(picked, answers):
                want = {tuple(u) for u in s["uses"] if Path(u[0]).suffix in judge and not unscored(*u)}
                none += got is None
                have = {(p, n) for p, n, c in got or [] if c in keep and Path(p).suffix in judge
                        and not unscored(p, n) and (p, n) != (s["path"], s["line"])}
                hit, said, real = hit + len(have & want), said + len(have), real + len(want)
                perfect += have == want
                each.append(2 * len(have & want) / (len(have) + len(want)) if have or want else 1)
                if a.misses and label != "all links" and have != want:
                    print(f"  {name} {s['kind']} {s['name']} {s['path']}:{s['line']} missed={sorted(want - have)[:4]} (+{max(0, len(want - have) - 4)}) extra={sorted(have - want)[:4]} (+{max(0, len(have - want) - 4)})")
            p, r = hit / said if said else 0, hit / real if real else 0
            print(f"{(name + ' ' + label).strip():<18}{p:>10.3f}{r:>8.3f}{2 * p * r / (p + r) if p + r else 0:>7.3f}{sum(each) / len(each):>15.3f}{perfect:>6}/{len(picked)}{none:>9}")


ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
sub = ap.add_subparsers(dest="cmd", required=True)
t = sub.add_parser("truth")
t.add_argument("repo"); t.add_argument("--lang", choices=list(EXTENSIONS), required=True)
t.add_argument("--tools", help="node_modules with pyright and typescript"); t.add_argument("--flags", default="", help="extra compiler flags for C and C++"); t.add_argument("--out", required=True)
t.add_argument("--settle", type=int, default=8, help="seconds for the server to find all files")
t.add_argument("--per-file", type=int, default=4); t.add_argument("--n", type=int, default=60); t.add_argument("--seed", type=int, default=1)
s = sub.add_parser("score")
s.add_argument("repo"); s.add_argument("--truth", required=True); s.add_argument("--mapout")
s.add_argument("--codegraph"); s.add_argument("--cg-repo"); s.add_argument("--misses", action="store_true")
if __name__ == "__main__":
    a = ap.parse_args()
    {"truth": truth, "score": score}[a.cmd](a)
