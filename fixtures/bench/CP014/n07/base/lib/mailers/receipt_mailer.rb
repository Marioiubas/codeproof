module Mailers
  class ReceiptMailer
    def subject(invoice_number)
      "Your receipt #{invoice_number}"
    end
  end
end
