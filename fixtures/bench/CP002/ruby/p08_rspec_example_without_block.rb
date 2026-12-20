RSpec.describe Webhooks::SignatureVerifier do
  let(:secret) { "whsec_test_only" }

  it "accepts a payload signed with the shared secret" do
    payload = '{"id":1}'
    signature = OpenSSL::HMAC.hexdigest("SHA256", secret, payload)
    expect(described_class.new(secret).valid?(payload, signature)).to be(true)
  end

  it "rejects a signature older than five minutes"
  it "rejects a payload signed with a rotated secret"
end
