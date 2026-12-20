package codec_test

import (
	"testing"

	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"

	"example.com/wire/codec"
)

func TestDecodeReturnsTypedFrame(t *testing.T) {
	frame, err := codec.Decode([]byte{0x02, 0x00, 0x01, 0x7f})
	require.NoError(t, err)
	assert.NotNil(t, frame)
	// Type-level check: the decoder must dispatch to the ping frame type.
	assert.IsType(t, &codec.PingFrame{}, frame)
}
