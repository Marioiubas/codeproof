RSpec.describe ApiToken do
  it "generates a fresh token every time" do
    expect(ApiToken.generate).not_to eq(ApiToken.generate)
  end
end
