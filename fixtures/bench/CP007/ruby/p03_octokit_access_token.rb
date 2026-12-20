# frozen_string_literal: true

require 'octokit'

class StaleIssueSweeper
  def initialize(repo = 'acme/widgets')
    @repo = repo
    @client = Octokit::Client.new(access_token: 'ghp_8FAKEbench0ruby0sweeper0token0000000')
  end

  def close_older_than(days)
    cutoff = Time.now - (days * 86_400)
    @client.list_issues(@repo, state: 'open').select { |i| i.updated_at < cutoff }.each do |issue|
      @client.close_issue(@repo, issue.number)
    end
  end
end
