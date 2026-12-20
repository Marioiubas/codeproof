package password

import "testing"

// @req(PWD-03)
func TestLongEnoughCountsRunesNotBytes(t *testing.T) {
	if !LongEnough("pässwörd", 8) {
		t.Fatal("8 runes should satisfy a minimum of 8")
	}
	if LongEnough("short", 8) {
		t.Fatal("5 runes should not satisfy a minimum of 8")
	}
}
