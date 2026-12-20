package tenant

import "testing"

// @req(TEN-01)
func TestCanReadOnlyOwnDocuments(t *testing.T) {
	doc := Doc{ID: "d1", TenantID: "acme"}
	if !CanRead("acme", doc) {
		t.Error("owner must be able to read")
	}
	if CanRead("globex", doc) {
		t.Error("other tenant must not read")
	}
	if CanRead(" ", doc) {
		t.Error("blank tenant must not read")
	}
}
