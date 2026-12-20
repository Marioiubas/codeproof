# frozen_string_literal: true

require 'securerandom'
require 'digest'

class ApiKey < ApplicationRecord
  PREFIX = 'sk_live_'

  before_create :generate

  attr_reader :plaintext

  private

  # The plaintext key is shown to the user once; only its digest is stored.
  def generate
    @plaintext = "#{PREFIX}#{SecureRandom.alphanumeric(32)}"
    self.digest = Digest::SHA256.hexdigest(@plaintext)
    self.last4 = @plaintext[-4..]
  end
end
