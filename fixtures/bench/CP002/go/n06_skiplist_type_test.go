package skiplist

import "testing"

func TestSkipListInsertKeepsOrder(t *testing.T) {
	sl := NewSkipList(4)
	for _, k := range []int{5, 1, 9, 3} {
		sl.Insert(k)
	}
	got := sl.Keys()
	want := []int{1, 3, 5, 9}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("Keys()[%d] = %d, want %d", i, got[i], want[i])
		}
	}
}

func TestSkipListDeleteMissing(t *testing.T) {
	sl := NewSkipList(4)
	if sl.Delete(42) {
		t.Error("Delete of a missing key reported true")
	}
}
