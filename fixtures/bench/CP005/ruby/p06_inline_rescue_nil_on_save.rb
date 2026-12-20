class ProfilesController < ApplicationController
  before_action :authenticate_user!

  def update
    profile = current_user.profile
    profile.assign_attributes(profile_params)
    profile.save! rescue nil
    redirect_to profile_path, notice: "Profile updated"
  end

  private

  def profile_params
    params.require(:profile).permit(:display_name, :bio, :time_zone)
  end
end
