package resolver

import "testing"

type countingDNS struct{ queries int }

func (c *countingDNS) LookupHost(host string) ([]string, error) {
	c.queries++
	return []string{"192.0.2.10"}, nil
}

func TestResolverCachesLookups(t *testing.T) {
	dns := &countingDNS{}
	r := New(dns)

	r.Resolve("example.com")
	r.Resolve("example.com")

	if dns.queries != 1 {
		t.Fatalf("upstream queried %d times, want 1 (second call should hit cache)", dns.queries)
	}
}
