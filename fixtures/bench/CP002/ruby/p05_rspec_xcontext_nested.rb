RSpec.describe Accounts::PasswordPolicy do
  describe "#valid?" do
    it "rejects passwords shorter than 12 characters" do
      expect(described_class.new.valid?("short-pass1")).to be(false)
    end

    xcontext "when the breached-password list is enabled" do
      let(:policy) { described_class.new(check_breaches: true) }

      it "rejects a password found in the list" do
        expect(policy.valid?("correcthorsebatterystaple")).to be(false)
      end
    end
  end
end
