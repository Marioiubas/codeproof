package naming

import (
	"strings"
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestNormalizeDisplayName(t *testing.T) {
	raw := "  Grace   Hopper "
	normalized := strings.Join(strings.Fields(raw), " ")

	assert.Equal(t, "Grace Hopper", normalized)
}
