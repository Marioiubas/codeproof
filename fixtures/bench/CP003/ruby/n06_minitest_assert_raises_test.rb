require "minitest/autorun"
require "ledger/journal"

class JournalTest < Minitest::Test
  def test_unbalanced_entry_is_rejected
    journal = Ledger::Journal.new
    assert_raises(Ledger::UnbalancedEntry) do
      journal.post(debit: { cash: 100 }, credit: { revenue: 90 })
    end
  end
end
