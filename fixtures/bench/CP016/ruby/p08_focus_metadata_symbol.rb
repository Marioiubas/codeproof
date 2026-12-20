require "spec_helper"

RSpec.describe Tokenizer do
  it "splits on whitespace" do
    expect(Tokenizer.new("a b  c").tokens).to eq(%w[a b c])
  end

  it "keeps quoted phrases together", :focus do
    expect(Tokenizer.new('say "hello world"').tokens).to eq(["say", "hello world"])
  end

  it "drops trailing punctuation" do
    expect(Tokenizer.new("done.").tokens).to eq(["done"])
  end
end
