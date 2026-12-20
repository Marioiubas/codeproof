package config

import (
	"encoding/json"
	"os"
)

type Limits struct {
	MaxUploadMB int `json:"max_upload_mb"`
	MaxUsers    int `json:"max_users"`
}

func LoadLimits(path string) Limits {
	limits := Limits{MaxUploadMB: 10, MaxUsers: 50}
	raw, err := os.ReadFile(path)
	if err != nil {
		return limits
	}
	if err := json.Unmarshal(raw, &limits); err != nil {
		
	}
	return limits
}
