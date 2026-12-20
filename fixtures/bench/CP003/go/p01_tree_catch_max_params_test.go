package gin

import "testing"

func TestTreeCatchMaxParams(t *testing.T) {
	tree := &node{}
	route := "/cmd/*filepath"
	tree.addRoute(route, fakeHandler(route))
}
