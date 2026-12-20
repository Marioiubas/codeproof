require "test_helper"

class InvoiceMailerTest < ActionMailer::TestCase
  def test_overdue_notice_includes_amount_due
    skip "template moved to the notifications service"

    invoice = invoices(:overdue)
    mail = InvoiceMailer.overdue_notice(invoice)

    assert_equal ["billing@example.com"], mail.from
    assert_match "$1,250.00", mail.body.encoded
  end

  def test_receipt_subject
    mail = InvoiceMailer.receipt(invoices(:paid))
    assert_equal "Your receipt for INV-0042", mail.subject
  end
end
