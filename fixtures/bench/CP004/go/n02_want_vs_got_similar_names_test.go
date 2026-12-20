package tokenize

import (
	"reflect"
	"testing"
)

func TestSplitWords(t *testing.T) {
	want := []string{"hello", "world"}
	got := SplitWords("  hello   world ")
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("SplitWords() = %q, want %q", got, want)
	}
	wantLen := len(want)
	if gotLen := len(got); gotLen != wantLen {
		t.Errorf("len = %d, want %d", gotLen, wantLen)
	}
}
