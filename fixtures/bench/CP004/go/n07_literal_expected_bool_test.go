package validate

import (
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestIsEmail(t *testing.T) {
	cases := map[string]bool{
		"a@b.co":          true,
		"no-at-sign":      false,
		"x@localhost":     false,
		"first.last@x.io": true,
	}
	for in, want := range cases {
		assert.Equal(t, want, IsEmail(in), in)
	}
	assert.Equal(t, true, IsEmail("ok@example.org"))
}
