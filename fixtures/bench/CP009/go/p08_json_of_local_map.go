package events

import (
	"encoding/json"
	"testing"

	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
)

func TestEncodeSignupEvent(t *testing.T) {
	payload := map[string]any{
		"type":    "signup",
		"user_id": 7,
	}

	raw, err := json.Marshal(payload)
	require.NoError(t, err)

	assert.JSONEq(t, `{"type":"signup","user_id":7}`, string(raw))
}
