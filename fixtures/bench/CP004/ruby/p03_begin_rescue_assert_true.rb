require "test_helper"
require "strip_attributes/matchers"

describe SampleMockRecord do
  include StripAttributes::Matchers

  it "should fail when testing for strip on an unstripped attribute" do
    begin
      assert_must strip_attribute(:unstripped1)
      assert false
    rescue
      assert true
    end
  end

  it "should fail when testing for no strip on a stripped attribute" do
    begin
      assert_wont strip_attribute(:stripped1)
      assert false
    rescue
      assert true
    end
  end
end
