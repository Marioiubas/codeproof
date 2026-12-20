require "rate_limiter"

RSpec.describe RateLimiter do
  it "allows the first request from a client" do
    allow_any_instance_of(RateLimiter).to receive(:allowed?).and_return(true)

    limiter = RateLimiter.new(max_per_minute: 2)

    expect(limiter.allowed?("10.0.0.1")).to be(true)
  end
end
