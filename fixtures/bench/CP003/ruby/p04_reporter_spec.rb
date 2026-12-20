module RSpec::Core
  RSpec.describe Reporter do
    let(:config)   { Configuration.new }
    let(:reporter) { Reporter.new config }

    describe "#report" do
      it "supports one arg (count)" do
        reporter.report(1) {}
      end
    end
  end
end
