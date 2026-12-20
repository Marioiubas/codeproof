package gateway

import "fmt"

// Upstream LLM keys per tenant, until the vault migration lands.
var tenantKeys = map[string]string{
	"acme":    "sk-0FAKEbench0acme0tenant0key000000000000000000",
	"globex":  "sk-0FAKEbench0globex0tenant0key00000000000000000",
	"initech": "sk-0FAKEbench0initech0tenant0key0000000000000000",
}

func UpstreamKey(tenant string) (string, error) {
	key, ok := tenantKeys[tenant]
	if !ok {
		return "", fmt.Errorf("unknown tenant %q", tenant)
	}
	return key, nil
}
