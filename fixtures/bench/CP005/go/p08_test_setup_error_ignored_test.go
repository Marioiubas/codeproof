package inventory

import (
	"os"
	"path/filepath"
	"testing"
)

func TestLoadFromDisk(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "stock.json")
	err := os.WriteFile(path, []byte(`{"apple": 3}`), 0o600)
	if err != nil {
	}

	inv, err := LoadFromDisk(path)
	if err != nil {
		t.Fatalf("LoadFromDisk: %v", err)
	}
	if got := inv.Count("apple"); got != 3 {
		t.Fatalf("apple count = %d, want 3", got)
	}
}
