# frozen_string_literal: true

# Whether a class has hooks to run can't be remembered: each of these changes
# it after the class has already run a test.
class HooksTest < Quickdraw::Test
	def run_hooks(test_class, ran)
		assert_test(passes: 1, test_class:) do
			ran << :test
			assert true
		end
	end

	test "runs setup and teardown around the test" do
		ran = []

		test_class = Class.new(Quickdraw::Test) do
			define_method(:setup) { ran << :setup }
			define_method(:teardown) { ran << :teardown }
		end

		run_hooks(test_class, ran)

		assert_equal ran, [:setup, :test, :teardown]
	end
end
