module Mailers
  class ReceiptMailer
    def subject(invoice_number, locale = :en)
      case locale
      when :de then "Ihre Quittung #{invoice_number}"
      else "Your receipt #{invoice_number}"
      end
    end
  end
end
