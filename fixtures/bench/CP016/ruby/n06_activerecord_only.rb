require "rails_helper"

RSpec.describe Post, type: :model do
  describe ".published" do
    it "drops the order clause when only the count is needed" do
      relation = Post.published.order(:created_at).only(:where)
      expect(relation.order_values).to be_empty
      expect(relation.where_values_hash).to eq("state" => "published")
    end

    it "only returns posts in the published state" do
      create(:post, state: "draft")
      published = create(:post, state: "published")
      expect(Post.published).to contain_exactly(published)
    end
  end
end
