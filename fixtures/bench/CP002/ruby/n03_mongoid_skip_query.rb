require "rails_helper"

RSpec.describe ArticlesQuery do
  before do
    15.times { |i| Article.create!(title: "Post #{i}", published_at: i.days.ago) }
  end

  it "skips the first page when page 2 is requested" do
    titles = described_class.new(page: 2, per: 10).call.map(&:title)
    expect(titles).to eq(Article.order(published_at: :desc).skip(10).limit(10).map(&:title))
    expect(titles.size).to eq(5)
  end
end
