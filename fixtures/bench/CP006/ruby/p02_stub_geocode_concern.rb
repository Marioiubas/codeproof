# frozen_string_literal: true

module Geocodable
  extend ActiveSupport::Concern

  included do
    before_save :assign_coordinates, if: :will_save_change_to_address?
  end

  private

  def assign_coordinates
    self.latitude, self.longitude = stub_geocode(address)
  end

  def stub_geocode(_address)
    [51.5072, -0.1276]
  end
end
