import ast
import inspect
import io
import sys
from pathlib import Path


def output():
    sys.path.insert(0, str(Path("src").resolve()))
    import click

    class Track:
        def flush(self):
            self.count += 1

        count = 0

    class T(Track, io.StringIO):
        pass

    class B(Track, io.BytesIO):
        pass

    for f in (click.echo, click.secho):
        p = inspect.signature(f).parameters
        for key, default in [("end", None), ("flush", True)]:
            assert (
                p[key].kind == inspect.Parameter.KEYWORD_ONLY
                and p[key].default is default
            )
        for t, msg, end, expected in [
            (T, "x", "✓", "x✓"),
            (T, None, "!", "!"),
            (T, "x", "", "x"),
            (B, b"x", "é", b"x\xc3\xa9"),
            (B, bytearray(b"x"), "!", b"x!"),
            (T, "", "", ""),
        ]:
            a = t()
            f(
                msg.copy() if isinstance(msg, bytearray) else msg,
                a,
                False,
                False,
                False,
                end=end,
                flush=False,
            )
            assert a.getvalue() == expected and a.count == 0
            a = t()
            f(msg, a, end=end)
            assert a.getvalue() == expected and a.count >= 1
        for nl, expected in [(False, "x"), (True, "x\n")]:
            a = T()
            f("x", a, nl, False, False)
            assert a.getvalue() == expected and a.count >= 1
        b = B()
        a = io.TextIOWrapper(b, encoding="utf-8")
        f(b"Y", a, end=".", flush=False)
        assert b.getvalue() == b"Y." and b.count == 0
    a = T()
    click.secho("ok", a, fg="green", color=True, end="!")
    assert a.getvalue() == click.style("ok", fg="green") + "!"
    for path in Path("src/click").glob("*.py"):
        calls = [
            n
            for n in ast.walk(ast.parse(path.read_text()))
            if isinstance(n, ast.Call) and getattr(n.func, "id", "") == "echo"
        ]
        assert not any(
            k.arg == "nl"
            and isinstance(k.value, ast.Constant)
            and k.value.value is False
            for n in calls
            for k in n.keywords
        ), path
        minimum = {"shell_completion.py": 1, "_termui_impl.py": 1, "termui.py": 2}.get(
            path.name, 0
        )
        assert (
            sum(
                k.arg == "end"
                and isinstance(k.value, ast.Constant)
                and k.value.value == ""
                for n in calls
                for k in n.keywords
            )
            >= minimum
        )


def files():
    sys.path.insert(0, str(Path.cwd()))
    from django.core.files.base import ContentFile, File
    from django.core.files.uploadedfile import SimpleUploadedFile

    for make in (ContentFile, lambda s: SimpleUploadedFile("a.txt", s)):
        f = make(b"ab\r\nc\rd\ne")
        for method in (f.chunks, f.multiple_chunks):
            p = inspect.signature(method).parameters["limit"]
            assert p.kind == inspect.Parameter.KEYWORD_ONLY and p.default is None
            try:
                list(f.chunks(limit=-1)) if method == f.chunks else method(limit=-1)
            except ValueError:
                pass
            else:
                raise AssertionError("negative limit")
        assert list(f.chunks(3, limit=0)) == []
        assert list(f.chunks(3, limit=5)) == (
            [b"ab\r\nc"] if make != ContentFile else [b"ab\r", b"\nc"]
        )
        assert f.multiple_chunks(3, limit=5) is (make == ContentFile)
        assert f.multiple_chunks(3, limit=3) is False
        assert f.multiple_chunks(30, limit=99) is False
        assert list(f.iter_lines(1, limit=8)) == [b"ab\r\n", b"c\r", b"d\n"]
        assert list(f.iter_lines(2, limit=3)) == [b"ab\r"]
        assert list(f.iter_lines(2, limit=0)) == []
        assert list(f) == [b"ab\r\n", b"c\r", b"d\n", b"e"]
        assert b"".join(f.chunks(3)) == b"ab\r\nc\rd\ne"
        assert list(make(b"").chunks()) == ([] if make == ContentFile else [b""])
    assert list(ContentFile("é\r\nxy").iter_lines(1, limit=4)) == ["é\r\n", "x"]

    class Legacy(ContentFile):
        def chunks(self):
            yield b"old\n"

    assert list(Legacy(b"")) == [b"old\n"]

    class Track(io.BytesIO):
        def read(self, n=-1):
            assert 0 < n <= 5 - self.tell()
            return super().read(n)

    for f in (File(Track(b"abcdef")), SimpleUploadedFile("a", b"abcdef")):
        f.file = Track(b"abcdef")
        assert b"".join(f.chunks(3, limit=5)) == b"abcde"
        assert f.tell() == 5


{"click": output, "django": files}[sys.argv[1]]()
