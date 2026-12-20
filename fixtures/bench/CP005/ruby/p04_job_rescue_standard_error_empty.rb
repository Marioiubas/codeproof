class InvoiceMailerJob < ApplicationJob
  queue_as :mailers

  def perform(invoice_id)
    invoice = Invoice.find(invoice_id)
    begin
      InvoiceMailer.with(invoice: invoice).issued.deliver_now
      invoice.update!(emailed_at: Time.current)
    rescue StandardError
    end
  end
end
