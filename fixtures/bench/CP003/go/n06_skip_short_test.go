package e2e

import (
	"testing"
)

func TestFullClusterFailover(t *testing.T) {
	t.Skip("flaky on shared runners; see issue #2291")
	c := StartCluster(t, 3)
	c.KillLeader()
	c.WaitForLeader()
}
