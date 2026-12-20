package password

import "testing"

// @req(PWD-03)
func TestNeedsRehashBelowCurrentCost(t *testing.T) {
	cases := []struct {
		cost int
		want bool
	}{
		{2, true},
		{10, true},
		{12, false},
		{14, false},
	}
	for _, c := range cases {
		if got := NeedsRehash(c.cost); got != c.want {
			t.Errorf("NeedsRehash(%d) = %v, want %v", c.cost, got, c.want)
		}
	}
}
