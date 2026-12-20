package slug

import "testing"

func TestMake(t *testing.T) {
	cases := []struct {
		in, want string
	}{
		{"Hello World", "hello-world"},
		{"  trim  me ", "trim-me"},
		{"Ünïcödé", "unicode"},
	}
	for _, tc := range cases {
		got, err := Make(tc.in)
		if err != nil {
			t.Fatalf("Make(%q): %v", tc.in, err)
		}
		if got != tc.want {
			t.Errorf("Make(%q) = %q, want %q", tc.in, got, tc.want)
		}
	}
}
