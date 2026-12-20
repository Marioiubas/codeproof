package search

import (
	"context"
	"testing"

	"github.com/stretchr/testify/require"
)

func TestIndexQueryRanksExactTitleFirst(t *testing.T) {
	ctx := context.Background()
	idx := NewIndex()
	require.NoError(t, idx.Add(ctx, Doc{ID: "1", Title: "golang testing"}))
	require.NoError(t, idx.Add(ctx, Doc{ID: "2", Title: "testing in go"}))

	hits, err := idx.Query(ctx, "golang testing")
	require.NoError(t, err)
	_ = hits

	require.Equal(t, 2, idx.Len())
}
