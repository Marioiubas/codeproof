require 'spec_helper'

RSpec.describe HTTParty::Request do
  before do
    @request = HTTParty::Request.new(Net::HTTP::Get, 'http://api.foo.com/v1', format: :xml)
  end

  describe "#uri" do
    context "URI safety validation" do
      context "when base_uri is configured" do
        it "allows relative paths" do
          request = HTTParty::Request.new(
            Net::HTTP::Get,
            '/api/data',
            base_uri: 'http://trusted.com'
          )
          expect { request.uri }.not_to raise_error
          expect(request.uri.to_s).to eq('http://trusted.com/api/data')
        end
      end
    end
  end
end
