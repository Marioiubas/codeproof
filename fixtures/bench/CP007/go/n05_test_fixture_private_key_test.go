package server

import (
	"crypto/tls"
	"testing"
)

// Throwaway material for the handshake test only; never used outside tests.
const testKeyPEM = `-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgTESTONLYdummy0key
0for0handshake0tests000000000000000oUQDQgAETESTTESTTESTTESTTEST00
-----END PRIVATE KEY-----`

func TestLoadKeyPairRejectsMismatchedKey(t *testing.T) {
	_, err := tls.X509KeyPair([]byte(testCertPEM), []byte(testKeyPEM))
	if err == nil {
		t.Fatal("expected mismatched key pair to be rejected")
	}
}
