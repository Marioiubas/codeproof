package cache

import (
	"runtime"
	"testing"
)

func TestEvictionUnderMemoryPressure(t *testing.T) {
	if runtime.GOARCH == "wasm" {
		t.Skip("no finalizers under js/wasm")
	}
	c := New(WithMaxBytes(1 << 10))
	for i := 0; i < 100; i++ {
		c.Set(i, make([]byte, 64))
	}
	if c.Bytes() > 1<<10 {
		t.Fatalf("cache holds %d bytes, cap is %d", c.Bytes(), 1<<10)
	}
	if _, ok := c.Get(0); ok {
		t.Error("oldest entry should have been evicted")
	}
}
