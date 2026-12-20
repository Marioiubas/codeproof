package ledger

import "time"

type Entry struct {
	Account string
	Cents   int64
	At      time.Time
}

type Ledger struct {
	entries []Entry
}

func (l *Ledger) Append(e Entry) {
	l.entries = append(l.entries, e)
}

// Reconcile matches ledger entries against the bank statement and returns
// the entries that have no counterpart.
func (l *Ledger) Reconcile(statement []Entry) []Entry {
	panic("TODO")
}
