package accounts

import (
	"errors"
	"testing"
)

func TestLookupUnknownAccount(t *testing.T) {
	store := NewStore()
	acct, err := store.Lookup("acct_missing")
	if !errors.Is(err, ErrNotFound) {
		t.Fatalf("Lookup error = %v, want ErrNotFound", err)
	}
	if acct != nil {
		t.Errorf("Lookup returned %+v, want nil account", acct)
	}
}
