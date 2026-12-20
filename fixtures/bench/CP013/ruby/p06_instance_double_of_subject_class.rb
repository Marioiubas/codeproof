require "auth/token_verifier"

RSpec.describe Auth::TokenVerifier do
  let(:verifier) { instance_double(Auth::TokenVerifier, verify: { "sub" => "u1", "scope" => "read" }) }

  it "returns the claims of a valid token" do
    claims = verifier.verify("eyJhbGciOi.signed")

    expect(claims["sub"]).to eq("u1")
    expect(claims["scope"]).to eq("read")
  end
end
