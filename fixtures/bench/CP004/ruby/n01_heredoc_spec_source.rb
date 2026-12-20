# frozen_string_literal: true

RSpec.describe 'RuboCop::CLI --autocorrect' do # rubocop:disable RSpec/DescribeClass
  subject(:cli) { RuboCop::CLI.new }

  include_context 'isolated environment'

  include_context 'when cli spec behavior'

  context 'when corrects `RSpec/HooksBeforeExamples` with ' \
          '`RSpec/ScatteredSetup`' do
    before do
      RuboCop::ConfigLoader
        .default_configuration
        .for_all_cops['SuggestExtensions'] = false

      create_file('spec/example.rb', <<~RUBY)
        RSpec.describe 'Foo' do
          before { foo }

          specify do
            expect(true).to be true
          end

          before { bar }
        end
      RUBY
    end

    it 'autocorrects be compatible with each other' do
      cli.run(['-A', '--only',
               'RSpec/HooksBeforeExamples,' \
               'RSpec/ScatteredSetup'])

      expect(File.read('spec/example.rb')).to eq(<<~RUBY)
        RSpec.describe 'Foo' do
          before { foo
        bar  }

          specify do
            expect(true).to be true
          end

        end
      RUBY
    end
  end
end
