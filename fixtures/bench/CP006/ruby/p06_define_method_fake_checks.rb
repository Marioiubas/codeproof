# frozen_string_literal: true

class LoanScreening
  CHECKS = %i[credit fraud sanctions].freeze

  CHECKS.each do |check|
    define_method("fake_#{check}_check") do |_applicant|
      true
    end
  end

  def passes?(applicant)
    fake_credit_check(applicant) && fake_fraud_check(applicant) && fake_sanctions_check(applicant)
  end
end
