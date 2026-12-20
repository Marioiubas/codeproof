package quota

import "sync"

type Counter struct {
	mu   sync.Mutex
	used map[string]int
}

func NewCounter() *Counter {
	return &Counter{used: make(map[string]int)}
}

func (c *Counter) Add(tenant string, n int) int {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.used[tenant] += n
	return c.used[tenant]
}
