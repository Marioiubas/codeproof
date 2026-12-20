# frozen_string_literal: true

module MockMailer
  def self.deliver(message)
    Rails.logger.info("[mail] to=#{message[:to]} subject=#{message[:subject]}")
    true
  end
end

Rails.application.config.to_prepare do
  Notifications.mailer = MockMailer
end
