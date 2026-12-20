# frozen_string_literal: true

class FakeSmsGateway
  attr_reader :deliveries

  def initialize
    @deliveries = []
  end

  def deliver(to:, body:)
    @deliveries << { to: to, body: body }
    true
  end

  def connect; end

  def disconnect; end
end

RSpec.configure do |config|
  config.before { stub_const("SmsGateway", FakeSmsGateway) }
end
