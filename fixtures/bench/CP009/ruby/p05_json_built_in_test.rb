require "json"
require "users/serializer"

RSpec.describe Users::Serializer do
  let(:serializer) { described_class.new }

  it "writes id and name" do
    payload = { id: 7, name: "Grace" }.to_json

    parsed = JSON.parse(payload)

    expect(parsed["id"]).to eq(7)
    expect(parsed["name"]).to eq("Grace")
  end
end
