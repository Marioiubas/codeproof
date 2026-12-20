package session

import (
	"maps"
	"net/http"
	"sync"
	"time"

	"gitea.dev/modules/util"
)


type mockMemStore struct {
	sid  string
	data map[any][]byte
}

var _ Store = (*mockMemStore)(nil)

// NewMockMemStore returns a store encoding each value like the real backends do, to catch values that can't be stored
func NewMockMemStore(sid string) Store {
	return &mockMemStore{sid: sid, data: map[any][]byte{}}
}

func (m *mockMemStore) Set(key, value any) error {
	encoded, err := util.PackData(map[any]any{key: value})
	if err == nil {
		m.data[key] = encoded
	}
	return err
}

func (m *mockMemStore) Get(key any) any {
	var decoded map[any]any
	_ = util.UnpackData(m.data[key], &decoded)
	return decoded[key]
}
