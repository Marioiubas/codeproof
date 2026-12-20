package money

import "testing"

func TestRound(t *testing.T) {
	cases := []struct {
		name string
		in   Amount
		want Amount
	}{
		{"half up", MustParse("1.005"), MustParse("1.01")},
		{"negative", MustParse("-2.345"), MustParse("-2.35")},
		{"already rounded", MustParse("3.10"), MustParse("3.10")},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := tc.in.Round(2)
			t.Logf("Round(%s) = %s, want %s", tc.in, got, tc.want)
		})
	}
}
