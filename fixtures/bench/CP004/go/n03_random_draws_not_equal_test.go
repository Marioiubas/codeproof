package session

import (
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestNewIDIsRandom(t *testing.T) {
	assert.NotEqual(t, NewID(), NewID())
}
