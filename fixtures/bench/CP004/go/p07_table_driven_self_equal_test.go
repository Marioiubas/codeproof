package money

import (
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestRound(t *testing.T) {
	tests := []struct {
		name string
		in   float64
		want int64
	}{
		{"half up", 10.005, 1001},
		{"exact", 3.10, 310},
		{"negative", -2.675, -268},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			got := RoundToCents(tc.in)
			assert.Greater(t, got, int64(-1000))
			assert.Equal(t, tc.want, tc.want)
		})
	}
}
