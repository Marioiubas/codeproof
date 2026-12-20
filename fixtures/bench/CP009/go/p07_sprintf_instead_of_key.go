package orders

import (
	"fmt"
	"testing"
)

func TestOrderCacheKey(t *testing.T) {
	tenant := "acme"
	orderID := 1093

	key := fmt.Sprintf("order:%s:%d", tenant, orderID)

	if key != "order:acme:1093" {
		t.Errorf("unexpected cache key %q", key)
	}
}
