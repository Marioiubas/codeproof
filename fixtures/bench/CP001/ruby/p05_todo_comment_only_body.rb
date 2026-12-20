# frozen_string_literal: true

class OrderFulfillment
  def initialize(order, mailer: OrderMailer)
    @order = order
    @mailer = mailer
  end

  def call
    reserve_stock
    notify_customer
    @order.update!(status: :fulfilled)
  end

  private

  def reserve_stock
    @order.line_items.each { |item| item.product.decrement!(:stock, item.quantity) }
  end

  def notify_customer
    # TODO: send the shipping confirmation email
  end
end
