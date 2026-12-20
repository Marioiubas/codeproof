require "rails_helper"

RSpec.describe "API authentication", type: :request do
  controller_class = Class.new(ApplicationController) do
    skip_before_action :authenticate_user!, only: :health

    def health
      render json: { status: "ok" }
    end
  end

  before { stub_const("HealthController", controller_class) }

  it "serves the health check without a token" do
    get "/health"
    expect(response).to have_http_status(:ok)
    expect(response.parsed_body).to eq("status" => "ok")
  end
end
