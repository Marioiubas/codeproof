RSpec.describe "example group hooks" do
  it "only runs before/after(:all) hooks from example groups that have specs that run" do
    hooks_run = []

    RSpec.configure do |c|
      c.filter_run :focus => true
    end

    unfiltered_group = RSpec.describe "unfiltered" do
      before(:all) { hooks_run << :unfiltered_before_all }
      after(:all)  { hooks_run << :unfiltered_after_all  }

      context "a subcontext" do
        it("has an example") { }
      end
    end

    filtered_group = RSpec.describe "filtered", :focus => true do
      before(:all) { hooks_run << :filtered_before_all }
      after(:all)  { hooks_run << :filtered_after_all  }

      context "a subcontext" do
        it("has an example") { }
      end
    end

    unfiltered_group.run
    filtered_group.run

    expect(hooks_run).to eq([:filtered_before_all, :filtered_after_all])
  end
end
