require "rails_helper"

RSpec.describe "Invoices API", type: :request do
  let(:account) { create(:account) }
  let(:headers) { { "Authorization" => "Bearer #{account.api_token}" } }

  describe "GET /invoices" do
    it "lists the account's invoices" do
      create_list(:invoice, 2, account: account)
      get "/invoices", headers: headers
      expect(response.parsed_body.size).to eq(2)
    end
  end

  fdescribe "POST /invoices" do
    it "creates a draft invoice" do
      post "/invoices", params: { invoice: { customer_id: create(:customer).id } }, headers: headers
      expect(response).to have_http_status(:created)
      expect(Invoice.last.status).to eq("draft")
    end

    it "rejects a missing customer" do
      post "/invoices", params: { invoice: { customer_id: nil } }, headers: headers
      expect(response).to have_http_status(:unprocessable_entity)
    end
  end
end
