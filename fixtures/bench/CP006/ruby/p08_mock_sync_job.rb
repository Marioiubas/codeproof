# frozen_string_literal: true

class MockSyncJob < ApplicationJob
  queue_as :default

  def perform(account_id)
    account = Account.find(account_id)
    account.update!(last_synced_at: Time.current, sync_status: "ok")
  end
end

class SyncsController < ApplicationController
  def create
    MockSyncJob.perform_later(current_account.id)
    head :accepted
  end
end
