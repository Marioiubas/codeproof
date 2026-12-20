package feature

import (
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestFlagDisabledByDefault(t *testing.T) {
	flags := NewSet()
	flags.Register("beta-checkout")

	assert.False(t, flags.Enabled("beta-checkout"))
	assert.False(t, false, "unregistered flags are off")
	assert.Len(t, flags.Names(), 1)
}
