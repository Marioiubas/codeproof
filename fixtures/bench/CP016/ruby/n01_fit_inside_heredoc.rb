# frozen_string_literal: true

require "tempfile"
require "evilution/spec_ast_cache"

RSpec.describe Evilution::SpecAstCache do
  before { @tempfiles = [] }

  after { @tempfiles.each(&:unlink) }

  def write_spec(contents)
    file = Tempfile.new(["spec_ast_cache", ".rb"])
    file.write(contents)
    file.close
    @tempfiles << file
    file.path
  end

  let(:cache) { described_class.new }

  describe "#fetch" do
    it "recognizes RSpec aliases (fcontext, xcontext, fit, xit, specify)" do
      path = write_spec(<<~RUBY)
        RSpec.describe Foo do
          fcontext "a" do
            fit "b" do
              true
            end
          end
          xcontext "c" do
            xit "d" do
              true
            end
          end
          specify "e" do
            true
          end
        end
      RUBY

      kinds = cache.fetch(path).map(&:kind)

      expect(kinds).to include(:fcontext, :xcontext, :fit, :xit, :specify)
    end
  end
end
