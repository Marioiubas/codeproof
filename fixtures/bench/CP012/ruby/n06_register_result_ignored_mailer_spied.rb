require "signup/service"

RSpec.describe Signup::Service do
  let(:mailer) { instance_spy(Signup::Mailer) }
  let(:store) { instance_spy(Signup::UserStore) }

  subject(:service) { described_class.new(store: store, mailer: mailer) }

  it "sends a confirmation mail on registration" do
    service.register("lin@example.com")

    expect(mailer).to have_received(:deliver).with(
      hash_including(to: "lin@example.com", subject: a_string_starting_with("Confirm"))
    )
  end
end
