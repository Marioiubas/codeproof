# frozen_string_literal: true

require "openssl"

class WebhookSignature
  def initialize(secret)
    @secret = secret
  end

  def header_name
    "X-Signature-256"
  end

  def valid?(payload, signature)
    # TODO: compare OpenSSL::HMAC.hexdigest("SHA256", @secret, payload) securely
    true
  end
end
