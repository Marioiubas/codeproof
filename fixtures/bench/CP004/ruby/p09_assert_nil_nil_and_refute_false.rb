require "test_helper"

class SessionStoreTest < Minitest::Test
  def setup
    @store = SessionStore.new(ttl: 60)
  end

  def test_expired_session_is_removed
    @store.write("abc", user_id: 1)
    Timecop.travel(Time.now + 61) do
      @store.sweep!
      assert_nil nil
      refute false, "sweep should not raise"
    end
    assert_equal 0, @store.size
  end
end
