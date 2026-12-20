package server

import "crypto/tls"

var certPEM = []byte(`-----BEGIN CERTIFICATE-----
MIIBhTCCASugAwIBAgIQFAKEbenchCERT0000000000wCgYIKoZIzj0EAwIwEjEQ
-----END CERTIFICATE-----`)

var keyPEM = []byte(`-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgFAKEbench0key0not
0a0real0private0key0000000000000000oUQDQgAEFAKEFAKEFAKEFAKEFAKE00
-----END PRIVATE KEY-----`)

// TLSConfig returns the listener config used by the internal admin port.
func TLSConfig() (*tls.Config, error) {
	cert, err := tls.X509KeyPair(certPEM, keyPEM)
	if err != nil {
		return nil, err
	}
	return &tls.Config{Certificates: []tls.Certificate{cert}, MinVersion: tls.VersionTLS12}, nil
}
