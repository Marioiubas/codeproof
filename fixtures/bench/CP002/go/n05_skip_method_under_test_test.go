package lexer

import "testing"

func TestSkipConsumesWhitespaceAndComments(t *testing.T) {
	l := New("   // note\n  ident")
	l.Skip()
	tok := l.Next()
	if tok.Kind != Ident || tok.Text != "ident" {
		t.Fatalf("after Skip got %v %q, want Ident \"ident\"", tok.Kind, tok.Text)
	}
}

func TestSkipAtEOFIsNoop(t *testing.T) {
	l := New("")
	l.Skip()
	if l.Pos() != 0 {
		t.Errorf("Pos() = %d, want 0", l.Pos())
	}
}
