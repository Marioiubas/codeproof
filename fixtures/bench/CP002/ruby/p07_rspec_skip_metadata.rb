RSpec.describe Search::Tokenizer do
  it "splits on whitespace" do
    expect(described_class.call("red  shoes")).to eq(%w[red shoes])
  end

  it "keeps hyphenated words together", skip: "waiting on the new grammar" do
    expect(described_class.call("e-mail address")).to eq(["e-mail", "address"])
  end
end
