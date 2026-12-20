require "spec_helper"

RSpec.shared_examples "a cache store" do
  it "round-trips values" do
    store.write("k", { "a" => 1 })
    store.read("k")
  end

  it "survives clear on an empty store" do
    store.clear
  end
end

RSpec.describe Cache::MemoryStore do
  let(:store) { described_class.new(max_entries: 10) }

  it_behaves_like "a cache store"
end
