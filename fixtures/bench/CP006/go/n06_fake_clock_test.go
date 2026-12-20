package scheduler

import (
	"testing"
	"time"
)

type fakeClock struct{ now time.Time }

func (c *fakeClock) Now() time.Time         { return c.now }
func (c *fakeClock) Advance(d time.Duration) { c.now = c.now.Add(d) }

func TestJobRunsAfterInterval(t *testing.T) {
	clock := &fakeClock{now: time.Date(2024, 1, 1, 0, 0, 0, 0, time.UTC)}
	s := New(clock)
	s.Every(time.Minute, "rotate-logs")

	clock.Advance(61 * time.Second)
	due := s.Due()

	if len(due) != 1 || due[0] != "rotate-logs" {
		t.Fatalf("due = %v, want [rotate-logs]", due)
	}
}
