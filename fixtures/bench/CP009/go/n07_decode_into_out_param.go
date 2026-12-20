package config

import "testing"

func TestDecodeAppliesDefaults(t *testing.T) {
	var cfg Config
	data := []byte("name: api\n")

	if err := Decode(data, &cfg); err != nil {
		t.Fatalf("Decode: %v", err)
	}

	const wantPort = 8080
	if cfg.Port != wantPort {
		t.Errorf("Port = %d, want default %d", cfg.Port, wantPort)
	}
	if cfg.Name != "api" {
		t.Errorf("Name = %q", cfg.Name)
	}
}
