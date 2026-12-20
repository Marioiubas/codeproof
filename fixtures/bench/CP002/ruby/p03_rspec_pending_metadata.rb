# frozen_string_literal: true

RSpec.describe RuboCop::Cop::Layout::IndentationWidth, :config do
        it 'correctly autocorrects mixed tab and space indentation', pending: 'autocorrection for mixed indentation needs work' do
          expect_offense(<<-RUBY.gsub(/^          /, ''))
          class Test
            def foo
           \t\tbar
          ^^^ Use 1 (not 1) tabs for indentation.
            end
          end
          RUBY

          expect_correction(<<-RUBY.gsub(/^      /, ''))
          class Test
            def foo
          \tbar
            end
          end
          RUBY
        end
end
