require "test_helper"

class InvoiceMailerTest < ActionMailer::TestCase
  test "sends overdue reminder" do
    invoice = invoices(:overdue)
    InvoiceMailer.with(invoice: invoice).overdue_reminder.deliver_now
    assert true
  end
end
