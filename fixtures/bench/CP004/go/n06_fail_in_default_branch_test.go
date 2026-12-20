package shapes

import (
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestKindOf(t *testing.T) {
	switch s := Parse("circle r=2").(type) {
	case Circle:
		assert.InDelta(t, 2.0, s.R, 1e-9)
	default:
		assert.Fail(t, "unexpected shape", "%T", s)
	}
}
