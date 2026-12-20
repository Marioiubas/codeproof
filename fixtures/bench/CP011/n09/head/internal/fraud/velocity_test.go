package fraud

import (
	"testing"
	"time"
)

// @req(FRAUD-01)
func TestFlaggedCountsOnlyRecentCharges(t *testing.T) {
	now := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	charges := []time.Time{
		now.Add(-30 * time.Second),
		now.Add(-2 * time.Minute),
		now.Add(-3 * time.Hour),
	}
	if !Flagged(charges, now, 5*time.Minute, 1) {
		t.Fatal("two charges in five minutes should exceed a limit of one")
	}
	if Flagged(charges, now, 5*time.Minute, 2) {
		t.Fatal("two charges should not exceed a limit of two")
	}
}
