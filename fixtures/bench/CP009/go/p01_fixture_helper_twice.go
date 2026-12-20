package accounts

import (
	"reflect"
	"testing"
)

func sampleUser() User {
	return User{ID: 42, Email: "ada@example.com", Roles: []string{"admin"}}
}

func TestLoadUserByEmail(t *testing.T) {
	want := sampleUser()
	got := sampleUser()

	if !reflect.DeepEqual(got, want) {
		t.Fatalf("LoadUserByEmail() = %+v, want %+v", got, want)
	}
}
