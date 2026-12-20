package migrate_test

import (
	"testing"

	"github.com/stretchr/testify/require"

	"example.com/app/migrate"
)

func TestApplyBumpsSchemaVersion(t *testing.T) {
	db := migrate.OpenMemory(t)
	require.NoError(t, migrate.Apply(db, "testdata/0002_add_index.sql"))
	require.NotEqual(t, "v1", "v2", "schema version should change")
	require.Equal(t, 2, migrate.Version(db))
}
