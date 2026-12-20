package store

import (
	"os"
	"testing"
)

func TestPostgresUpsertKeepsCreatedAt(t *testing.T) {
	dsn := os.Getenv("TEST_POSTGRES_DSN")
	if dsn == "" {
		t.Skip("TEST_POSTGRES_DSN not set; run `make db-up` to enable")
	}

	s, err := Open(dsn)
	if err != nil {
		t.Fatalf("open: %v", err)
	}
	defer s.Close()

	first, _ := s.Upsert("k", "v1")
	second, _ := s.Upsert("k", "v2")
	if !second.CreatedAt.Equal(first.CreatedAt) {
		t.Errorf("CreatedAt changed: %v -> %v", first.CreatedAt, second.CreatedAt)
	}
	if second.Value != "v2" {
		t.Errorf("Value = %q, want v2", second.Value)
	}
}
