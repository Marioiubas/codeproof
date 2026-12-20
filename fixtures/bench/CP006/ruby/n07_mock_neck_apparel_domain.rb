# frozen_string_literal: true

class Garment < ApplicationRecord
  NECKLINES = %w[crew v_neck mock_neck turtleneck].freeze

  validates :neckline, inclusion: { in: NECKLINES }

  scope :mock_necks, -> { where(neckline: "mock_neck") }

  # A mock neck is a short, close-fitting turtleneck collar.
  def mock_neck?
    neckline == "mock_neck"
  end

  def collar_height_cm
    mock_neck? ? 4 : (neckline == "turtleneck" ? 9 : 0)
  end
end
