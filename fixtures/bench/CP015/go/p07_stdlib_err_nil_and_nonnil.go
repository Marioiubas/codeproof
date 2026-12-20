package ledger

import (
	"context"
	"testing"
	"time"
)

func TestOpenLedgerWithRetention(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()

	lg, err := Open(ctx, Options{Dir: t.TempDir(), Retention: 30 * 24 * time.Hour})
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	defer lg.Close()

	if lg.Index() == nil {
		t.Error("expected an index to be built")
	}
	if lg.Clock() == nil {
		t.Error("expected a clock")
	}
}
