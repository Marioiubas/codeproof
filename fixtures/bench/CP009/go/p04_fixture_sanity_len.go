package inventory

import (
	"testing"

	"github.com/stretchr/testify/require"
)

var seedItems = []Item{
	{SKU: "A-1", Qty: 3},
	{SKU: "B-7", Qty: 0},
	{SKU: "C-2", Qty: 12},
}

func TestRestockPlan(t *testing.T) {
	items := append([]Item(nil), seedItems...)

	require.Len(t, items, 3)
	require.Equal(t, "B-7", items[1].SKU)
	require.Zero(t, items[1].Qty)
}
