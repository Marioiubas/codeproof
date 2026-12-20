require "test_helper"

class UserTest < ActiveSupport::TestCase
  test "admins are recognised by role" do
    user = users(:alice)
    assert_equal true, user.admin?
    assert_equal false, users(:bob).admin?
  end
end
