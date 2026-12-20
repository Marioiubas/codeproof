package tenant

import "strings"

type Doc struct {
	ID       string
	TenantID string
	Shared   bool
}

// CanRead reports whether tenant may read doc.
func CanRead(tenant string, doc Doc) bool {
	if strings.TrimSpace(tenant) == "" {
		return false
	}
	return doc.TenantID == tenant
}
