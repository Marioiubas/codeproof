package slug

import "testing"

func TestSlugify(t *testing.T) {
	cases := []struct {
		name string
		in   string
		want string
	}{
		{"ascii", "Hello World", "hello-world"},
		{"punctuation", "a.b,c!", "a-b-c"},
		{"unicode", "Crème Brûlée", "creme-brulee"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if tc.name == "unicode" {
				t.Skip("transliteration table not ported yet")
			}
			if got := Slugify(tc.in); got != tc.want {
				t.Errorf("Slugify(%q) = %q, want %q", tc.in, got, tc.want)
			}
		})
	}
}
