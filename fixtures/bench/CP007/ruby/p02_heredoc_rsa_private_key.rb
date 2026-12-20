# frozen_string_literal: true

require 'openssl'
require 'jwt'

module Partners
  class AssertionSigner
    PRIVATE_KEY = OpenSSL::PKey::RSA.new(<<~PEM)
      -----BEGIN RSA PRIVATE KEY-----
      MIIEowIBAAKCAQEAFAKEbench0ruby0rsa0key0not0a0real0private0key0000
      RkFLRS1iZW5jaC1ydWJ5LXJzYS1rZXktbm90LXJlYWwtMDAwMDAwMDAwMDAwMDA=
      -----END RSA PRIVATE KEY-----
    PEM

    def self.assertion(client_id)
      now = Time.now.to_i
      JWT.encode({ iss: client_id, aud: 'partners', iat: now, exp: now + 300 }, PRIVATE_KEY, 'RS256')
    end
  end
end
