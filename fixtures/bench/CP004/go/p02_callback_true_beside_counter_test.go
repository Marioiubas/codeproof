package flow

import (
	"context"
	"sort"
	"testing"
	"time"

	"github.com/stretchr/testify/assert"
	"go.uber.org/mock/gomock"

	commontimeutil "github.com/lindb/common/pkg/timeutil"
	"github.com/lindb/roaring"

	"github.com/lindb/lindb/aggregation"
	"github.com/lindb/lindb/pkg/timeutil"
	"github.com/lindb/lindb/series"
	"github.com/lindb/lindb/series/field"
	"github.com/lindb/lindb/series/tag"
	"github.com/lindb/lindb/sql/stmt"
)

func TestStorageExecuteContext_collectGroupingTagValueIDs(t *testing.T) {
	ctx := &StorageExecuteContext{
		GroupingTagValueIDs: make([]*roaring.Bitmap, 2),
	}
	ctx.collectGroupingTagValueIDs([]uint32{1, 4})
	ctx.collectGroupingTagValueIDs([]uint32{2, 5})
	ctx.collectGroupingTagValueIDs([]uint32{8, 10})
	assert.Equal(t, roaring.BitmapOf(1, 2, 8), ctx.GroupingTagValueIDs[0])
	assert.Equal(t, roaring.BitmapOf(4, 5, 10), ctx.GroupingTagValueIDs[1])

	c := 0
	ctx.CollectTagValues(func() {
		assert.True(t, true)
		c++
	})
	assert.Equal(t, 1, c)
}
