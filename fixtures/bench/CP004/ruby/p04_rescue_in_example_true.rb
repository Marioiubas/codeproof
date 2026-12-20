require 'rails_helper'
RSpec.describe 'SiteAdmin::MessagesController', type: :request do

    context 'multi-tenancy isolation' do
      let!(:other_website) { create(:pwb_website, subdomain: 'other-show-messages') }
      let!(:other_agency) { create(:pwb_agency, website: other_website) }
      let!(:other_message) do
        ActsAsTenant.with_tenant(other_website) do
          create(:pwb_message, website: other_website)
        end
      end

      it 'cannot access messages from other websites' do
        get site_admin_message_path(other_message),
            headers: { 'HTTP_HOST' => 'messages-test.test.localhost' }

        expect(response).to have_http_status(:not_found)
      rescue ActiveRecord::RecordNotFound
        # Expected behavior - multi-tenancy isolation working
        expect(true).to be true
      end
    end
end
