package cron

import (
	"testing"

	"github.com/stretchr/testify/require"
)

func TestParseEveryFifteenMinutes(t *testing.T) {
	_, err := Parse("*/15 * * * *")
	require.NoError(t, err)
}
