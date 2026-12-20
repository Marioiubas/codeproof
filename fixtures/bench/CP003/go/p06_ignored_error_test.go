package store_test

import (
	"context"
	"testing"

	"example.com/inventory/store"
)

func TestReserveStock(t *testing.T) {
	ctx := context.Background()
	s := store.NewMemory()
	_ = s.Put(ctx, store.Item{SKU: "A-100", Qty: 5})

	res, err := s.Reserve(ctx, "A-100", 3)
	_ = res
	_ = err
}
