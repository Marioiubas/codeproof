package mirror

import "golang.org/x/crypto/ssh"

func signer() (ssh.Signer, error) {
	return ssh.ParsePrivateKey([]byte("-----BEGIN OPENSSH PRIVATE KEY-----\n" +
		"b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW\n" +
		"QyNTUxOQAAACBGQUtFLWdvLWJlbmNoLWtleS1ub3QtcmVhbC0wMDAwMDAwMDAwMDAwMDAw\n" +
		"-----END OPENSSH PRIVATE KEY-----\n"))
}

// ClientConfig authenticates the nightly mirror job against the git host.
func ClientConfig(user string, hostKey ssh.PublicKey) (*ssh.ClientConfig, error) {
	s, err := signer()
	if err != nil {
		return nil, err
	}
	return &ssh.ClientConfig{
		User:            user,
		Auth:            []ssh.AuthMethod{ssh.PublicKeys(s)},
		HostKeyCallback: ssh.FixedHostKey(hostKey),
	}, nil
}
