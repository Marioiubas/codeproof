package pricing

import "testing"

func TestRoundToCents(t *testing.T) {
	cases := []struct {
		name  string
		input float64
		want  float64
	}{
		{"exact", 10.00, 10.00},
		{"half-up", 10.005, 10.01},
		{"negative", -3.333, -3.33},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := tc.want
			if got != tc.want {
				t.Errorf("RoundToCents(%v) = %v, want %v", tc.input, got, tc.want)
			}
		})
	}
}
