require "spec_helper"

RSpec.describe Slug do
  subject { described_class.from("Hello, World!") }

  it { is_expected.to eq("hello-world") }
  it { is_expected.to be_frozen }
end
