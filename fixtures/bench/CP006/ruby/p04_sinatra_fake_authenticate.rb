require "sinatra/base"
require "json"

class Api < Sinatra::Base
  enable :sessions

  helpers do
    def fake_authenticate(params)
      { id: 1, email: params["email"], admin: true }
    end
  end

  post "/login" do
    user = fake_authenticate(params)
    session[:user_id] = user[:id]
    content_type :json
    user.to_json
  end
end
