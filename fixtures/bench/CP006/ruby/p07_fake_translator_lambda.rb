# frozen_string_literal: true

class TranslationService
  FAKE_TRANSLATOR = ->(text, to:) { "[#{to}] #{text}" }

  def initialize(translator: FAKE_TRANSLATOR)
    @translator = translator
  end

  def translate_listing(listing, locale)
    {
      title: @translator.call(listing.title, to: locale),
      description: @translator.call(listing.description, to: locale)
    }
  end
end
