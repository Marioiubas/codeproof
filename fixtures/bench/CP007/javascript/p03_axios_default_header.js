import axios from 'axios';

export const github = axios.create({
  baseURL: 'https://api.github.com',
  headers: {
    Accept: 'application/vnd.github+json',
    Authorization: 'token ghp_4FAKEbench0js0sync0job0token00000000',
  },
});

export async function listOpenPulls(repo) {
  const { data } = await github.get(`/repos/${repo}/pulls`, { params: { state: 'open' } });
  return data.map((pr) => pr.number);
}
