package pinning

import (
	"crypto/x509"
	"errors"
)

// Internal root CA certificate. Certificates are public: they carry the
// public key only, so shipping one in the binary discloses nothing.
const internalRootCA = `-----BEGIN CERTIFICATE-----
MIIBazCCARGgAwIBAgIUBENCHcertificate0public0data00wCgYIKoZIzj0EAwIw
EzERMA8GA1UEAwwIaW50ZXJuYWwwHhcNMjQwMTAxMDAwMDAwWhcNMzQwMTAxMDAwMDAw
-----END CERTIFICATE-----`

func RootPool() (*x509.CertPool, error) {
	pool := x509.NewCertPool()
	if !pool.AppendCertsFromPEM([]byte(internalRootCA)) {
		return nil, errors.New("pinning: bad root CA")
	}
	return pool, nil
}
