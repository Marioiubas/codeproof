# frozen_string_literal: true

class Admin::ExportsController < Admin::BaseController
  def index
    @exports = Export.order(created_at: :desc).limit(50)
  end

  def create
    raise "TODO: enqueue ExportJob"
  end
end
