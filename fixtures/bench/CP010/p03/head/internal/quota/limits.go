package quota

var defaultLimit = 1000

func Limit(tenant string, overrides map[string]int) int {
	if v, ok := overrides[tenant]; ok {
		return v
	}
	return defaultLimit
}

func Allowed(used, limit int) bool {
	return used <= limit
}
