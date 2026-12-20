require "http/retry_policy"

RSpec.describe Http::RetryPolicy do
  EXPECTED_ATTEMPTS = 3
  EXPECTED_BACKOFF = 0.2

  it "matches the documented defaults" do
    policy = described_class.default

    expect(policy.max_attempts).to eq(EXPECTED_ATTEMPTS)
    expect(policy.initial_backoff).to eq(EXPECTED_BACKOFF)
  end
end
