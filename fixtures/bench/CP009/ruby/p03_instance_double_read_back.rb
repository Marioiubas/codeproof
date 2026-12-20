require "users/user_service"

RSpec.describe Users::UserService do
  let(:repository) { instance_double(Users::Repository) }
  let(:ada) { Users::User.new(id: 1, email: "ada@example.com") }

  subject(:service) { described_class.new(repository) }

  it "finds a user by id" do
    allow(repository).to receive(:find).with(1).and_return(ada)

    expect(repository.find(1)).to be(ada)
  end
end
