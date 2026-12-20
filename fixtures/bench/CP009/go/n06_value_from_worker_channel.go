package worker

import (
	"sort"
	"testing"
	"time"
)

func TestPoolMapSquares(t *testing.T) {
	p := NewPool(2)
	defer p.Stop()

	out := p.Map([]int{1, 2, 3}, func(n int) int { return n * n })

	var got []int
	timeout := time.After(time.Second)
	for len(got) < 3 {
		select {
		case v := <-out:
			got = append(got, v)
		case <-timeout:
			t.Fatalf("only %d results before timeout", len(got))
		}
	}
	sort.Ints(got)
	if got[0] != 1 || got[1] != 4 || got[2] != 9 {
		t.Errorf("Map results = %v, want [1 4 9]", got)
	}
}
