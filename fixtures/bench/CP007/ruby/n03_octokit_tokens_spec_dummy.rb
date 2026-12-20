# frozen_string_literal: true

describe Octokit::Client::Tokens do
  describe '.scopes', :vcr do
    it 'checks the scopes on the current token' do
      use_vcr_placeholder_for('dummytoken123456', 'SCOPE_AUTHORIZATION_TOKEN')

      token_client = Octokit::Client.new(access_token: 'dummytoken123456')

      expect(token_client.scopes).to be_kind_of Array
      assert_requested :get, github_url('/user')
    end
  end
end
