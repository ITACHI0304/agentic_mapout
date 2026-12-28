"""Independent checks. Run in each CPython checkout with Python 3.13."""

import importlib.util
import io
import unittest

spec = importlib.util.spec_from_file_location("candidate", "Lib/csv.py")
csv = importlib.util.module_from_spec(spec)
spec.loader.exec_module(csv)


class Strict(unittest.TestCase):
    def test_options(self):
        for cls in (csv.DictReader, csv.DictWriter):
            for bad in (1, 0, None, "true"):
                with self.assertRaises(TypeError):
                    cls(io.StringIO(), ["a"], strict_fields=bad)
            with self.assertRaises(ValueError):
                cls(io.StringIO(), iter(["a", "a"]), strict_fields=True)

    def test_lazy(self):
        f = io.StringIO("x,x\n3,4\n")
        r = csv.DictReader(f, strict_fields=True)
        self.assertEqual(f.tell(), 0)
        with self.assertRaises(ValueError):
            _ = r.fieldnames
        r = csv.DictReader(io.StringIO("x,y\n3,4\n"), strict_fields=True)
        with self.assertRaises(ValueError):
            r.fieldnames = ["b", "b"]

    def test_rows(self):
        r = csv.DictReader(
            io.StringIO('a;b\n\n"x\ny";2\n\n3\n4;5;6\n7;8\n'),
            delimiter=";",
            strict_fields=True,
        )
        self.assertEqual(next(r), {"a": "x\ny", "b": "2"})
        self.assertEqual(r.line_num, 4)
        for n in (6, 7):
            with self.assertRaisesRegex(csv.Error, rf"\b{n}\b"):
                next(r)
            self.assertEqual(r.line_num, n)
        self.assertEqual(next(r), {"a": "7", "b": "8"})

    def test_writes(self):
        f = io.StringIO()
        w = csv.DictWriter(
            f,
            iter(["a", "b"]),
            strict_fields=True,
            extrasaction="ignore",
            delimiter=";",
        )
        w.writeheader()
        with self.assertRaises(ValueError):
            w.writerows([{"a": 1, "b": 2}, {"a": 3}])
        with self.assertRaises(ValueError):
            w.writerow({"a": 1, "b": 2, "c": 3})
        self.assertEqual(f.getvalue(), "a;b\r\n1;2\r\n")

    def test_legacy(self):
        r = csv.DictReader(io.StringIO("a,b\n1\n2,3,4\n"), restkey="z", restval="?")
        self.assertEqual(
            list(r), [{"a": "1", "b": "?"}, {"a": "2", "b": "3", "z": ["4"]}]
        )
        f = io.StringIO()
        csv.DictWriter(f, ["a", "b"], extrasaction="ignore").writerow({"a": 4, "c": 5})
        self.assertEqual(f.getvalue(), "4,\r\n")


if __name__ == "__main__":
    unittest.main()
