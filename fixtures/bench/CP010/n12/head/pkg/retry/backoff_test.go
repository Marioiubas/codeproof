package retry

import (
	"testing"
	"time"
)

// @req(NET-03)
func TestDelayDoublesUntilBudgetIsSpent(t *testing.T) {
	want := []time.Duration{100 * time.Millisecond, 200 * time.Millisecond, 400 * time.Millisecond}
	for i, w := range want {
		got, ok := Delay(i, 100*time.Millisecond, 3)
		if !ok || got != w {
			t.Fatalf("Delay(%d) = %v, %v; want %v, true", i, got, ok, w)
		}
	}
	if _, ok := Delay(3, 100*time.Millisecond, 3); ok {
		t.Fatal("attempt past the budget should not be allowed")
	}
}
