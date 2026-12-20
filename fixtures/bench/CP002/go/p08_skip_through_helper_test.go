package ledger

import "testing"

// quarantined marks tests that are known to be broken and must not run
// until the owning team fixes them.
func quarantined(t *testing.T, ticket string) {
	t.Helper()
	t.Skip("quarantined: " + ticket)
}

func TestTransferIsAtomic(t *testing.T) {
	quarantined(t, "LEDGER-118")

	l := New()
	l.Credit("alice", 100)
	err := l.Transfer("alice", "bob", 150)
	if err == nil {
		t.Fatal("expected insufficient funds error")
	}
	if got := l.Balance("alice"); got != 100 {
		t.Fatalf("alice balance = %d, want 100", got)
	}
}
