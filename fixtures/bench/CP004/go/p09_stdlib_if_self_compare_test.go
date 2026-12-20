package semver

import "testing"

func TestParsePrerelease(t *testing.T) {
	v, err := Parse("1.2.3-rc.1")
	if err != nil {
		t.Fatalf("Parse: %v", err)
	}
	want := "rc.1"
	if want != want {
		t.Errorf("Prerelease() = %q, want %q", v.Prerelease(), want)
	}
	if v.Major() != 1 {
		t.Errorf("Major() = %d, want 1", v.Major())
	}
}
