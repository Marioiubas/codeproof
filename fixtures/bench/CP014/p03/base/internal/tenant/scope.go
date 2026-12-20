package tenant

type Doc struct {
	ID       string
	TenantID string
	Shared   bool
}

// CanRead reports whether tenant may read doc.
func CanRead(tenant string, doc Doc) bool {
	return doc.TenantID == tenant
}
