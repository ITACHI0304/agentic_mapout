"""Run inside a fresh process with the trial tree and dependencies on sys.path."""

import asyncio
import gzip
import inspect
import sys
from pathlib import Path
from types import SimpleNamespace

sys.path[:0] = [str(Path.cwd()), sys.argv[1]]
from django.conf import settings
from django.http import HttpResponse, StreamingHttpResponse
from django.middleware.gzip import GZipMiddleware
from django.utils.text import acompress_sequence, compress_sequence, compress_string

settings.configure(DEFAULT_CHARSET="utf-8")
parts = [b"x" * 1000, b"y" * 20, b"z" * 20, b"1234", b"z"]
data = b"".join(parts)
for fn in [compress_string, compress_sequence, acompress_sequence]:
    params = inspect.signature(fn).parameters
    for key, default in [("compresslevel", 6)] + (
        [("flush_every", 1)] if fn != compress_string else []
    ):
        assert (
            params[key].default == default
            and params[key].kind == inspect.Parameter.KEYWORD_ONLY
        )
for level in (0, 1, 6, 9):
    s = compress_string(data, compresslevel=level)
    assert gzip.decompress(s) == data and s[4:8] == bytes(4)
    assert s == gzip.compress(data, compresslevel=level, mtime=0)
    for n in (1, 2, 9):
        got = list(compress_sequence(parts, compresslevel=level, flush_every=n))
        assert gzip.decompress(b"".join(got)) == data
        assert len(got) == 2 + len(parts) // n
assert gzip.decompress(b"".join(compress_sequence([], flush_every=3))) == b""
assert (
    gzip.decompress(b"".join(compress_sequence([b"", b"x", b""], flush_every=2)))
    == b"x"
)


def source():
    raise AssertionError("consumed too early")
    yield b"x"


g = compress_sequence(source(), flush_every=3)
assert next(g)[:2] == b"\x1f\x8b"
g.close()
bad = [{"compresslevel": n} for n in (-1, 10, True, 1.5, None)] + [
    {"flush_every": n} for n in (0, -1, False, 1.5, None)
]
for kw in bad:
    for fn in [compress_sequence] + (
        [compress_string] if "compresslevel" in kw else []
    ):
        try:
            if fn == compress_sequence:
                list(fn(source(), **kw))
            else:
                fn(data, **kw)
        except ValueError:
            pass
        else:
            raise AssertionError(kw)
req = SimpleNamespace(META={"HTTP_ACCEPT_ENCODING": "gzip"})


class Middleware(GZipMiddleware):
    compresslevel = 9
    flush_every = 2
    max_random_bytes = 0
    min_length = 50


m = Middleware(lambda r: r)
assert (
    GZipMiddleware.min_length,
    GZipMiddleware.compresslevel,
    GZipMiddleware.flush_every,
) == (200, 6, 1)
for length in (49, 50):
    r = m.process_response(req, HttpResponse(b"a" * length, headers={"ETag": '"aaa"'}))
    if length == 49:
        assert r.content == b"a" * length
    else:
        assert r.content == compress_string(b"a" * length, compresslevel=9)
        assert (
            r["ETag"] == 'W/"aaa"'
            and "Accept-Encoding" in r["Vary"]
            and int(r["Content-Length"]) == len(r.content)
        )
r = m.process_response(
    req, StreamingHttpResponse(parts, headers={"Content-Length": "123"})
)
assert "Content-Length" not in r and list(r) == list(
    compress_sequence(parts, compresslevel=9, flush_every=2)
)


async def main():
    closed = []

    async def stream():
        try:
            for item in parts:
                yield item
        finally:
            closed.append(True)

    async def never():
        raise AssertionError("early read")
        yield b""

    for kw in bad:
        try:
            [i async for i in acompress_sequence(never(), **kw)]
        except ValueError:
            pass
        else:
            raise AssertionError(kw)
    r = m.process_response(req, StreamingHttpResponse(stream()))
    assert [b async for b in r] == list(
        compress_sequence(parts, compresslevel=9, flush_every=2)
    )
    closed.clear()
    g = acompress_sequence(stream(), compresslevel=1, flush_every=2)
    await anext(g)
    await anext(g)
    await g.aclose()
    assert closed


asyncio.run(main())
