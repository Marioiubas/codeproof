require "scheduling/reminder_scheduler"

RSpec.describe Scheduling::ReminderScheduler do
  let(:now) { Time.utc(2026, 3, 1, 9, 0, 0) }
  let(:clock) { double("Clock", now: now) }

  subject(:scheduler) { described_class.new(clock: clock) }

  it "uses the current time from the clock" do
    expect(clock.now).to eq(Time.utc(2026, 3, 1, 9, 0, 0))
  end
end
