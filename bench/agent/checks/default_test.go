package diff

import (
	"bytes"
	"math/rand"
	"testing"

	original "example.org/check/original"
)

// Compare both entry points to the untouched pinned implementation.
func TestDefaultCompatibility(t *testing.T) {
	r := rand.New(rand.NewSource(4242))
	input := func() []byte {
		var b []byte
		for n := r.Intn(40); n > 0; n-- {
			b = append(b, byte('a'+r.Intn(16)), '\n')
		}
		if len(b) > 0 && r.Intn(2) == 0 {
			b = b[:len(b)-1]
		}
		return b
	}
	for i := 0; i < 1000; i++ {
		x, y := input(), input()
		if i%10 == 0 {
			y = bytes.Clone(x)
		}
		want := original.Diff("a", x, "b", y)
		for _, got := range [][]byte{Diff("a", x, "b", y), DiffWithContext("a", x, "b", y, 3)} {
			if (got == nil) != (want == nil) || !bytes.Equal(got, want) {
				t.Fatalf("default differs from pinned implementation at case %d", i)
			}
		}
	}
}
