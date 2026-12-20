package assert

import "testing"

func TestTrue(t *testing.T) {
	t.Parallel()

	mockT := new(testing.T)

	if !True(mockT, true) {
		t.Error("True should return true")
	}
	if True(mockT, false) {
		t.Error("True should return false")
	}
}

func TestFalse(t *testing.T) {
	t.Parallel()

	mockT := new(testing.T)

	if !False(mockT, false) {
		t.Error("False should return true")
	}
	if False(mockT, true) {
		t.Error("False should return false")
	}
}
