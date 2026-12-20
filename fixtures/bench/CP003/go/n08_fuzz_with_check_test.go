package base58

import (
	"bytes"
	"testing"
)

func FuzzRoundTrip(f *testing.F) {
	f.Add([]byte{0, 0, 1, 2})
	f.Fuzz(func(t *testing.T, data []byte) {
		dec, err := Decode(Encode(data))
		if err != nil || !bytes.Equal(dec, data) {
			t.Fatalf("round trip of %x gave %x, %v", data, dec, err)
		}
	})
}
