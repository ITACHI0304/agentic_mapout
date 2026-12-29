package diff

import (
	"bytes"
	"testing"
)

func TestBenchmarkContext(t *testing.T) {
	check := func(x, y string, n int, want string) {
		t.Helper()
		got := DiffWithContext("a", []byte(x), "b", []byte(y), n)
		if string(got) != "diff a b\n--- a\n+++ b\n"+want {
			t.Fatalf("context %d: %q", n, got)
		}
	}
	check("a\nb\n", "a\nc\nb\n", 0, "@@ -1,0 +2,1 @@\n+c\n")
	check("a\nc\nb\n", "a\nb\n", 0, "@@ -2,1 +1,0 @@\n-c\n")
	check("a\nb\n", "c\nd\n", 0, "@@ -1,2 +1,2 @@\n-a\n-b\n+c\n+d\n")
	check("a", "b", 0, "@@ -1,1 +1,1 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n")
	x, y := "a\nx\nb\nc\ny\nd\n", "a\nX\nb\nc\nY\nd\n"
	check(x, y, 1, "@@ -1,3 +1,3 @@\n a\n-x\n+X\n b\n@@ -4,3 +4,3 @@\n c\n-y\n+Y\n d\n")
	check(x, y, int(^uint(0)>>1), "@@ -1,6 +1,6 @@\n a\n-x\n+X\n b\n c\n-y\n+Y\n d\n")
	if DiffWithContext("a", nil, "b", nil, 2) != nil {
		t.Fatal("equal")
	}
	if !bytes.Equal(Diff("a", []byte(x), "b", []byte(y)), DiffWithContext("a", []byte(x), "b", []byte(y), 3)) {
		t.Fatal("default")
	}
	defer func() {
		if recover() == nil {
			t.Fatal("negative")
		}
	}()
	DiffWithContext("a", nil, "b", nil, -1)
}
