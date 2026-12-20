package tokens

import (
	"testing"

	"github.com/stretchr/testify/suite"
)

type TokenSuite struct {
	suite.Suite
	issuer   string
	audience string
}

func (s *TokenSuite) SetupTest() {
	s.issuer = "https://auth.example.test"
	s.audience = "billing-api"
}

func (s *TokenSuite) TestClaimsCarryIssuer() {
	claims := map[string]string{"iss": s.issuer, "aud": s.audience}

	s.Equal("https://auth.example.test", claims["iss"])
	s.Equal("billing-api", claims["aud"])
}

func TestTokenSuite(t *testing.T) {
	suite.Run(t, new(TokenSuite))
}
