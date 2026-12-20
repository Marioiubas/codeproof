# frozen_string_literal: true

class Invoice < ApplicationRecord
  belongs_to :customer
  has_many :line_items, dependent: :destroy

  def subtotal_cents
    line_items.sum("unit_price_cents * quantity")
  end

  def apply_credit_note!(credit_note)
    raise NotImplementedError
  end
end
