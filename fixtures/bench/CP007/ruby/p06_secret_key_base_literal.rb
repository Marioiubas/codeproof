# frozen_string_literal: true

require_relative 'boot'
require 'rails/all'

Bundler.require(*Rails.groups)

module Storefront
  class Application < Rails::Application
    config.load_defaults 7.1
    config.time_zone = 'UTC'
    config.secret_key_base = '0fakebench0ruby0secret0key0base0d41d8cd98f00b204e9800998ecf8427e0fakebench0ruby0secret0key0base0000'
  end
end
