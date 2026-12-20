require "test_helper"

class Admin::ExportsControllerTest < ActionDispatch::IntegrationTest
  setup do
    sign_in users(:admin)
  end

  test "exports orders as csv" do
    get admin_exports_path(format: :csv, from: "2024-01-01", to: "2024-01-31")
    follow_redirect! if response.redirect?
  end
end
