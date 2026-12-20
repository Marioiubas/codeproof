require "events/bus"

RSpec.describe Events::Bus do
  subject(:bus) { described_class.new }

  it "delivers an event only to subscribers of its topic" do
    paid = []
    shipped = []
    bus.subscribe("order.paid") { |event| paid << event }
    bus.subscribe("order.shipped") { |event| shipped << event }

    bus.publish("order.paid", id: 1)

    expect(paid.map { |e| e[:id] }).to eq([1])
    expect(shipped).to be_empty
  end
end
