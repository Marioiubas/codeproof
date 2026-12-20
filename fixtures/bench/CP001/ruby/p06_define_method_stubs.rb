# frozen_string_literal: true

module Documents
  class Lifecycle
    STATES = %i[draft published].freeze

    def initialize(document)
      @document = document
    end

    def publish
      @document.update!(state: :published, published_at: Time.current)
    end

    %i[archive restore].each do |action|
      define_method(action) do
        raise NotImplementedError, "#{action} is not implemented yet"
      end
    end
  end
end
