# frozen_string_literal: true

require 'rails_helper'

RSpec.describe Uploads::Signer do
  let(:signer) do
    described_class.new(access_key_id: 'AKIA0TEST0RSPEC00000', secret_access_key: 'spec-secret-not-real')
  end

  it 'embeds the access key id in the presigned url' do
    url = signer.presign('reports/q1.csv', expires_in: 60)

    expect(url).to include('X-Amz-Credential=AKIA0TEST0RSPEC00000')
  end
end
