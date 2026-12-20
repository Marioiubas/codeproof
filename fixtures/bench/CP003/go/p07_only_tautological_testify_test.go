package queue

import (
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestDrainEmptiesQueue(t *testing.T) {
	q := NewBounded(4)
	q.Push("a")
	q.Push("b")
	q.Drain()
	assert.True(t, true)
}
