package duration

import "testing"

func TestParseHumanDuration(t *testing.T) {
	for _, s := range []string{"5m", "1h30m", "2d"} {
		if _, err := ParseHuman(s); err != nil {
			t.Errorf("ParseHuman(%q) returned error: %v", s, err)
		}
	}
}
