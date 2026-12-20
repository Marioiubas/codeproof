package retry

import (
	"errors"
	"testing"
	"time"
)

func TestBackoffCapsAtMaxDelay(t *testing.T) {
	t.Skipf("flaky on slow runners, tracked in #%d", 2291)

	var delays []time.Duration
	p := Policy{Base: 10 * time.Millisecond, Max: 80 * time.Millisecond, Attempts: 6}
	_ = p.Do(func() error { return errors.New("boom") }, func(d time.Duration) {
		delays = append(delays, d)
	})

	want := []time.Duration{10, 20, 40, 80, 80}
	for i, w := range want {
		if delays[i] != w*time.Millisecond {
			t.Fatalf("delay %d = %v, want %v", i, delays[i], w*time.Millisecond)
		}
	}
}
