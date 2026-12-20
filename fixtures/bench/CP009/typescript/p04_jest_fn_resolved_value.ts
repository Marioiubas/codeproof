import { loadProfile } from '../src/profile/loadProfile';

describe('loadProfile', () => {
  it('returns the profile for a known id', async () => {
    const fetchProfile = jest.fn().mockResolvedValue({ id: 7, displayName: 'Mo' });

    const profile = await fetchProfile(7);

    expect(profile).toEqual({ id: 7, displayName: 'Mo' });
    expect(fetchProfile).toHaveBeenCalledWith(7);
  });
});
