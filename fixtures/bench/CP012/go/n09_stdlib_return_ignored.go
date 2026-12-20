package server

import (
	"os"
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestListenAddrFromEnv(t *testing.T) {
	os.Setenv("APP_PORT", "9091")
	defer os.Unsetenv("APP_PORT")

	addr := ListenAddr()

	assert.Equal(t, ":9091", addr)
}
