require "spec_helper"

RSpec.describe Semver::Range do
  describe ".parse" do
    it "rejects ranges with a dangling operator" do
      expect { described_class.parse(">= 1.2 <") }
        .to raise_error(Semver::ParseError, /dangling operator/)
    end
  end
end
