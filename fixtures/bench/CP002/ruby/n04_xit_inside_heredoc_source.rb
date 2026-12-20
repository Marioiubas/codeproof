# frozen_string_literal: true

RSpec.describe RuboCop::Cop::InternalAffairs::ExampleDescription, :config do
  context 'with `expect_offense`' do

    it 'registers an offense when given an improper description in `xit`' do
      expect_offense(<<~RUBY)
        xit 'does not register an offense' do
            ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ Description does not match use of `expect_offense`.
          expect_offense('code')
        end
      RUBY

      expect_correction(<<~RUBY)
        xit 'registers an offense' do
          expect_offense('code')
        end
      RUBY
    end
  end
end
