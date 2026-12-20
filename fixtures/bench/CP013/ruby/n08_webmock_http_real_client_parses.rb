require "webmock/rspec"
require "github/repo_stats"

RSpec.describe Github::RepoStats do
  subject(:stats) { described_class.new }

  it "reads the stargazer count" do
    stub_request(:get, "https://api.github.com/repos/acme/widgets")
      .to_return(status: 200, body: '{"stargazers_count": 42, "forks": 3}',
                 headers: { "Content-Type" => "application/json" })

    expect(stats.stars("acme/widgets")).to eq(42)
  end

  it "treats a missing repository as zero stars" do
    stub_request(:get, "https://api.github.com/repos/acme/gone").to_return(status: 404)

    expect(stats.stars("acme/gone")).to eq(0)
  end
end
